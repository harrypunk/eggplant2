use std::sync::Arc;

use crate::manager::effect::Effect;
use eggplant_agent::RunId;
use eggplant_agent_editor::AgentToolRuntime;

use super::{
    runtime::AgentRuntime,
    surface::AgentSurface,
    tools::ToolContext,
    ui_state::{AgentUiAction, AgentUiState},
};

/// Root-supplied capabilities needed to accept and dispatch an Agent submission.
pub(crate) trait SubmissionContext {
    fn runtime(&self) -> &AgentRuntime;
    fn runtime_mut(&mut self) -> &mut AgentRuntime;
    fn ui(&self) -> &AgentUiState;
    fn ui_mut(&mut self) -> &mut AgentUiState;
    fn submission_surface(&self) -> Option<AgentSurface>;
    fn project_available(&self) -> bool;
    fn tool_context(&self) -> Option<ToolContext>;
    fn tools(&self) -> Arc<dyn AgentToolRuntime>;
    fn execute_prompt_command(
        &mut self,
        invocation: super::PromptCommandInvocation,
    ) -> Option<Effect>;
    fn compact_submission(&mut self, _accepted: &AcceptedSubmission) -> Option<Effect> {
        None
    }
    fn notify(&mut self, message: String) -> Option<Effect>;
}

/// Root coordination required after interrupting the active Agent run.
pub(crate) trait InterruptionContext {
    fn runtime(&self) -> &AgentRuntime;
    fn runtime_mut(&mut self) -> &mut AgentRuntime;
    fn persist_finalized(&mut self) -> Option<Effect>;
}

enum Submission {
    Inactive,
    Command(super::PromptCommandInvocation),
    Rejected(SubmissionRejection),
    Accepted(AcceptedSubmission),
}

enum SubmissionRejection {
    EmptyPrompt,
    AlreadyRunning,
    Compacting,
    MissingProject,
    MissingProvider,
    Command(String),
}

impl SubmissionRejection {
    fn message(self) -> String {
        match self {
            Self::EmptyPrompt => "Enter a prompt".to_string(),
            Self::AlreadyRunning => "Agent is already running".to_string(),
            Self::Compacting => "Compaction in progress; wait for it to finish".to_string(),
            Self::MissingProject => "Open a project to use the agent".to_string(),
            Self::MissingProvider => {
                "No model available; use /provider or Space a i to log in".to_string()
            }
            Self::Command(message) => message,
        }
    }
}

#[derive(Clone)]
pub(crate) struct AcceptedSubmission {
    pub(crate) prompt: String,
}

impl Submission {
    fn evaluate(context: &impl SubmissionContext) -> Self {
        if context.submission_surface().is_none() {
            return Self::Inactive;
        }
        let prompt = context.ui().prompt();
        let prompt = prompt.trim();
        if prompt.starts_with('/') {
            return match super::submission(prompt, context.ui().command_state().selected()) {
                Some(Ok(invocation)) => Self::Command(invocation),
                Some(Err(error)) => Self::Rejected(SubmissionRejection::Command(error.to_string())),
                None => Self::Inactive,
            };
        }
        if let Some(rejection) = rejection(context, prompt) {
            return Self::Rejected(rejection);
        }
        Self::Accepted(AcceptedSubmission {
            prompt: prompt.to_string(),
        })
    }
}

fn rejection(context: &impl SubmissionContext, prompt: &str) -> Option<SubmissionRejection> {
    if prompt.is_empty() {
        return Some(SubmissionRejection::EmptyPrompt);
    }
    if context.runtime().session().is_running() {
        return Some(SubmissionRejection::AlreadyRunning);
    }
    if context.runtime().is_compacting() {
        return Some(SubmissionRejection::Compacting);
    }
    if !context.project_available() {
        return Some(SubmissionRejection::MissingProject);
    }
    if context.runtime().provider().is_none() {
        return Some(SubmissionRejection::MissingProvider);
    }
    None
}

pub(crate) fn submit(context: &mut impl SubmissionContext) -> Option<Effect> {
    match Submission::evaluate(context) {
        Submission::Inactive => None,
        Submission::Command(command) => execute_prompt_command(context, command),
        Submission::Rejected(rejection) => context.notify(rejection.message()),
        Submission::Accepted(accepted) => context
            .compact_submission(&accepted)
            .or_else(|| start_run(context, accepted)),
    }
}

pub(crate) fn start_run(
    context: &mut impl SubmissionContext,
    accepted: AcceptedSubmission,
) -> Option<Effect> {
    let surface = context.submission_surface()?;
    let thinking_id = context.runtime().thinking_id();
    let projection = context.runtime().context_projection_for(&accepted.prompt);
    let history = projection.history.clone();
    let history_base = history.len();
    let editor_context = context.ui().context().cloned();
    let started = context.runtime_mut().begin(
        accepted.prompt.clone(),
        editor_context,
        chrono::Utc::now().timestamp_millis(),
    )?;
    context.runtime_mut().record_context_projection(projection);
    context.ui_mut().reduce(AgentUiAction::RunStarted {
        surface,
        run_id: started.id,
    });
    let run_id = started.id;
    let provider = context.runtime().provider()?;
    let cancellation = context.runtime_mut().begin_cancellation();
    Some(Effect::feature(ProviderAgentRun {
        run_id,
        prompt: accepted.prompt,
        cancellation,
        provider,
        tools: context.tools(),
        context: context.tool_context()?,
        progress: RunProgress {
            history,
            history_base,
            thinking_id,
            ..RunProgress::default()
        },
        retry: context.runtime().retry_executor(),
    }))
}

pub(crate) fn resume_run(
    context: &mut impl SubmissionContext,
    run_id: RunId,
    continuation: eggplant_agent::AgentContinuation,
) -> Result<ProviderAgentRun, String> {
    let provider = context
        .runtime()
        .provider()
        .ok_or_else(|| "agent provider is no longer available".to_string())?;
    let tool_context = context
        .tool_context()
        .ok_or_else(|| "agent tool context is unavailable".to_string())?;
    let cancellation = context.runtime_mut().begin_cancellation();
    let thinking_id = context.runtime().thinking_id();
    Ok(ProviderAgentRun {
        run_id,
        prompt: String::new(),
        cancellation,
        provider,
        tools: context.tools(),
        context: tool_context,
        progress: RunProgress {
            thinking_id,
            ..RunProgress::from(continuation)
        },
        retry: context.runtime().retry_executor(),
    })
}

fn execute_prompt_command(
    context: &mut impl SubmissionContext,
    invocation: super::PromptCommandInvocation,
) -> Option<Effect> {
    context.ui_mut().complete_prompt_command();
    context.execute_prompt_command(invocation)
}

pub(crate) fn interrupt(context: &mut impl InterruptionContext) -> Option<Effect> {
    if context.runtime().is_compacting() {
        context.runtime().cancel_compaction();
        return None;
    }
    context.runtime().cancel_active();
    context.runtime_mut().session_mut().cancel();
    context.runtime_mut().clear_suspension();
    context.persist_finalized()
}

#[cfg(test)]
pub(crate) use super::run::{MAX_TOOL_OUTPUT, ProviderRound, RoundAction, RoundTerminal};
pub(crate) use super::run::{ProviderAgentRun, RunProgress};

#[cfg(test)]
mod tests {
    use std::{future::Future, sync::Arc};

    use eggplant_agent::{
        AgentEvent, AgentProvider, AgentRequest, CancellationToken, MessageRole, ProviderMessage,
        RunStatus, ToolResultStatus,
    };
    use eggplant_agent_storage::SessionStore as _;

    use super::*;
    use crate::{
        agent::{
            commands::{command_next, command_quick_fill, handle_general_action, handle_input},
            dialog::{close, open},
            panel::{
                close_panel_input, enter_insert_mode, enter_normal_mode, focus_panel_input,
                toggle_help, toggle_panel,
            },
            registry::ToolRegistry,
        },
        component::text_input::TextInputEvent,
        data_object::{Context, GeneralAction, Model, Visibility},
        manager::message_manager::MessageManager,
        startup::initial_model as build_model,
        test_utils::input_context,
        test_utils::open_file,
        tools::ToolKind,
    };

    fn perform(manager: &MessageManager, model: &mut Model, effect: Effect) -> Option<Effect> {
        let Effect::Feature(request) = effect else {
            panic!("expected agent effect");
        };
        manager.update(model, request.perform())
    }

    fn perform_to_completion(manager: &MessageManager, model: &mut Model, effect: Effect) {
        let mut next = Some(effect);
        let mut remaining = 16;
        while let Some(effect) = next {
            assert!(
                remaining > 0,
                "agent effects did not reach a terminal state"
            );
            remaining -= 1;
            next = perform(manager, model, effect);
        }
    }

    #[derive(Debug)]
    struct TestProvider;

    impl AgentProvider for TestProvider {
        fn stream<'a>(
            &'a self,
            request: AgentRequest,
            mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>,
        > {
            Box::pin(async move {
                if request.prompt.eq_ignore_ascii_case("fail") {
                    on_event(AgentEvent::Failed("injected provider failure".to_string()));
                } else {
                    on_event(AgentEvent::TextDelta("Test response to: ".to_string()));
                    on_event(AgentEvent::TextDelta(request.prompt));
                }
                on_event(AgentEvent::Complete);
                Ok(())
            })
        }
    }

    fn initial_model(path: Option<std::path::PathBuf>) -> color_eyre::Result<Model> {
        let mut model = build_model(path)?;
        model.agent.set_provider(Arc::new(TestProvider));
        model
            .agent
            .set_provider_metadata("test".to_string(), Some("echo".to_string()));
        Ok(model)
    }

    #[derive(Default)]
    struct FakeWork {
        runtime: AgentRuntime,
        ui: AgentUiState,
        active: bool,
        project: bool,
        opened: Option<crate::agent::PromptCommand>,
        argument: Option<String>,
        notifications: Vec<String>,
        finalized: bool,
    }

    impl SubmissionContext for FakeWork {
        fn runtime(&self) -> &AgentRuntime {
            &self.runtime
        }

        fn runtime_mut(&mut self) -> &mut AgentRuntime {
            &mut self.runtime
        }

        fn ui(&self) -> &AgentUiState {
            &self.ui
        }

        fn ui_mut(&mut self) -> &mut AgentUiState {
            &mut self.ui
        }

        fn submission_surface(&self) -> Option<AgentSurface> {
            self.active.then_some(AgentSurface::Dialog)
        }

        fn project_available(&self) -> bool {
            self.project
        }

        fn tool_context(&self) -> Option<ToolContext> {
            Some(ToolContext::default())
        }

        fn tools(&self) -> Arc<dyn AgentToolRuntime> {
            Arc::new(ToolRegistry::standard())
        }

        fn execute_prompt_command(
            &mut self,
            invocation: crate::agent::PromptCommandInvocation,
        ) -> Option<Effect> {
            self.argument = invocation.argument().map(str::to_string);
            self.opened = Some(invocation.command().clone());
            None
        }

        fn notify(&mut self, message: String) -> Option<Effect> {
            self.notifications.push(message);
            None
        }
    }

    impl InterruptionContext for FakeWork {
        fn runtime(&self) -> &AgentRuntime {
            &self.runtime
        }

        fn runtime_mut(&mut self) -> &mut AgentRuntime {
            &mut self.runtime
        }

        fn persist_finalized(&mut self) -> Option<Effect> {
            self.finalized = true;
            None
        }
    }

    #[test]
    fn submission_policy_runs_without_the_application_model() {
        let mut context = FakeWork::default();
        context.ui.set_prompt("hello");

        assert!(submit(&mut context).is_none());
        assert_eq!(context.ui.prompt(), "hello");
        assert!(context.notifications.is_empty());

        context.active = true;
        assert!(submit(&mut context).is_none());
        assert_eq!(context.notifications, ["Open a project to use the agent"]);
        assert_eq!(context.ui.prompt(), "hello");
        assert!(context.runtime.session().run().is_none());

        context.project = true;
        context.runtime.set_provider(Arc::new(TestProvider));
        assert!(submit(&mut context).is_some());
        assert_eq!(context.ui.prompt(), "");
        assert!(context.runtime.session().is_running());
    }

    #[test]
    fn missing_provider_preserves_the_prompt_and_suggests_login() {
        let mut context = FakeWork {
            active: true,
            project: true,
            ..FakeWork::default()
        };
        context.ui.set_prompt("hello");

        assert!(submit(&mut context).is_none());

        assert_eq!(
            context.notifications,
            ["No model available; use /provider or Space a i to log in"]
        );
        assert_eq!(context.ui.prompt(), "hello");
        assert!(context.runtime.session().run().is_none());
    }

    #[test]
    fn command_and_interruption_follow_ups_use_the_abstract_context() {
        let mut context = FakeWork {
            active: true,
            project: true,
            ..FakeWork::default()
        };
        context.ui.set_prompt("/provider ");
        assert_eq!(context.ui.command_state().selected(), None);

        assert!(submit(&mut context).is_none());
        assert_eq!(
            context.opened,
            Some(crate::agent::resolve("/provider").unwrap())
        );
        assert_eq!(context.ui.prompt(), "");

        context.ui.set_prompt("/provider");
        assert!(
            context
                .ui
                .quick_fill_prompt_command(crate::agent::PromptCommandMovement::Current)
        );
        context.ui.handle_input_event(TextInputEvent::Insert(' '));
        assert_eq!(context.ui.command_state().selected(), None);
        context.ui.backspace();
        assert_eq!(context.ui.prompt(), "/provider");
        context.opened = None;
        assert!(submit(&mut context).is_none());
        assert_eq!(
            context.opened,
            Some(crate::agent::resolve("/provider").unwrap())
        );
        assert_eq!(context.ui.prompt(), "");

        context.ui.set_prompt("/thinking");
        context.opened = None;
        assert!(submit(&mut context).is_none());
        assert_eq!(
            context.opened,
            Some(crate::agent::resolve("/thinking").unwrap())
        );

        context.ui.set_prompt("/sessions");
        context.opened = None;
        assert!(submit(&mut context).is_none());
        assert_eq!(
            context.opened,
            Some(crate::agent::resolve("/sessions").unwrap())
        );

        context.ui.set_prompt("/restore ses-react2");
        context.opened = None;
        context.argument = None;
        assert!(submit(&mut context).is_none());
        assert_eq!(
            context.opened,
            Some(crate::agent::resolve("/restore").unwrap())
        );
        assert_eq!(context.argument.as_deref(), Some("ses-react2"));
        assert_eq!(context.ui.prompt(), "");

        context.ui.set_prompt("/restore");
        context.opened = None;
        context.argument = None;
        context.notifications.clear();
        assert!(submit(&mut context).is_none());
        assert_eq!(context.ui.prompt(), "/restore");
        assert_eq!(context.opened, None);
        assert_eq!(context.argument, None);
        assert_eq!(context.notifications, ["Usage: /restore <session-id>"]);

        context.ui.set_prompt("/new");
        context.opened = None;
        assert!(submit(&mut context).is_none());
        assert_eq!(context.opened, Some(crate::agent::resolve("/new").unwrap()));

        context.ui.set_prompt("next");
        context
            .runtime
            .begin("next".to_string(), None, 123)
            .unwrap();
        assert!(interrupt(&mut context).is_none());
        assert_eq!(
            context.runtime.session().run().unwrap().status,
            RunStatus::Cancelled
        );
        assert!(context.finalized);
    }

    #[test]
    fn dialog_requires_a_project_but_not_an_open_workspace_file() {
        let mut empty = Model::default();
        assert!(open(&mut empty).is_some());
        assert!(!empty.agent.dialog_open());

        let workspace = tempfile::tempdir().unwrap();
        let mut model = initial_model(Some(workspace.path().to_path_buf())).unwrap();
        assert!(open(&mut model).is_none());
        assert!(model.agent.dialog_open());
        assert_eq!(model.agent.prompt(), "");
        assert!(model.agent.context().is_none());
        close(&mut model);

        let external = tempfile::tempdir().unwrap();
        let path = external.path().join("dependency.rs");
        std::fs::write(&path, "fn dependency() {}\n").unwrap();
        open_file(&mut model, &path);
        assert!(open(&mut model).is_none());
        assert!(model.agent.dialog_open());
        assert_eq!(model.agent.prompt(), "");
        assert!(model.agent.context().is_none());
        close(&mut model);

        let standalone = tempfile::tempdir().unwrap();
        let path = standalone.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(path)).unwrap();
        assert!(open(&mut model).is_some());
        assert!(!model.agent.dialog_open());
    }

    #[test]
    fn dialog_submits_without_an_active_buffer() {
        let directory = tempfile::tempdir().unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        open(&mut model);
        for character in "hello".chars() {
            handle_input(&mut model, TextInputEvent::Insert(character));
        }

        let effect = submit(&mut model).unwrap();
        let manager = MessageManager::default();
        if let Some(storage) = perform(&manager, &mut model, effect) {
            perform(&manager, &mut model, storage);
        }

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert!(
            model.agent.session().messages()[1]
                .text
                .contains("Test response to: hello")
        );
    }

    #[test]
    fn panel_input_shares_prompt_and_submits_through_the_same_run_workflow() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        open_file(&mut model, &path);
        model.tools.active_tool = Some(ToolKind::Agent);
        model.tools.visibility = Visibility::Displayed;

        focus_panel_input(&mut model);
        assert_eq!(
            model.current_focus,
            crate::data_object::FocusTarget::ToolsPanel
        );
        assert_eq!(input_context(&model), Some(Context::AgentChat));
        assert_eq!(model.agent.prompt(), "");
        enter_insert_mode(&mut model);
        assert_eq!(input_context(&model), Some(Context::AgentChatInsert));
        handle_input(&mut model, TextInputEvent::Insert('?'));
        assert_eq!(model.agent.prompt(), "?");

        let effect = submit(&mut model).unwrap();
        let manager = MessageManager::default();
        if let Some(storage) = perform(&manager, &mut model, effect) {
            perform(&manager, &mut model, storage);
        }
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert!(
            model.agent.session().messages()[1]
                .text
                .contains("Test response to: ?")
        );

        enter_normal_mode(&mut model);
        assert_eq!(
            model.current_focus,
            crate::data_object::FocusTarget::ToolsPanel
        );
        assert_eq!(input_context(&model), Some(Context::AgentChat));
        close_panel_input(&mut model);
        assert_eq!(model.current_focus, crate::data_object::FocusTarget::Editor);
        assert_ne!(input_context(&model), Some(Context::AgentChat));
    }

    #[test]
    fn panel_help_owns_input_and_closes_without_moving_focus() {
        let mut model = Model {
            current_focus: crate::data_object::FocusTarget::ToolsPanel,
            ..Model::default()
        };
        model.tools.active_tool = Some(ToolKind::Agent);
        model.tools.visibility = Visibility::Displayed;

        toggle_help(&mut model);
        assert!(model.agent.help_visible());
        assert!(model.modal.is_active(Context::AgentChatHelp));
        assert_eq!(input_context(&model), Some(Context::AgentChatHelp));
        assert!(model.context_stack.is_empty());
        assert_eq!(
            model.current_focus,
            crate::data_object::FocusTarget::ToolsPanel
        );

        toggle_help(&mut model);
        assert!(!model.agent.help_visible());
        assert!(!model.modal.is_active(Context::AgentChatHelp));
        assert_eq!(input_context(&model), Some(Context::AgentChat));
        assert_eq!(
            model.current_focus,
            crate::data_object::FocusTarget::ToolsPanel
        );

        toggle_help(&mut model);
        close_panel_input(&mut model);
        assert!(!model.agent.help_visible());
        assert!(!model.modal.is_active(Context::AgentChatHelp));
        assert!(model.context_stack.is_empty());
    }

    #[test]
    fn panel_chat_requires_a_project_but_not_an_open_buffer() {
        let directory = tempfile::tempdir().unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        assert!(model.editor.active_buffer().is_none());
        model.tools.active_tool = Some(ToolKind::Agent);
        model.tools.visibility = Visibility::Displayed;

        focus_panel_input(&mut model);
        assert_eq!(input_context(&model), Some(Context::AgentChat));
        handle_input(&mut model, TextInputEvent::Insert('x'));
        assert_eq!(model.agent.prompt(), "");
        enter_insert_mode(&mut model);
        for character in "explain @main.rs".chars() {
            handle_input(&mut model, TextInputEvent::Insert(character));
        }
        let effect = submit(&mut model).unwrap();
        let manager = MessageManager::default();
        if let Some(storage) = perform(&manager, &mut model, effect) {
            perform(&manager, &mut model, storage);
        }

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert!(
            model.agent.session().messages()[1]
                .text
                .contains("explain @main.rs")
        );
        assert!(
            model
                .agent
                .runtime()
                .run_context(model.agent.session().run().unwrap().id)
                .is_none()
        );
    }

    #[test]
    fn slash_prompt_commands_do_not_start_an_agent_run() {
        let directory = tempfile::tempdir().unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model.tools.active_tool = Some(ToolKind::Agent);
        model.tools.visibility = Visibility::Displayed;
        focus_panel_input(&mut model);
        enter_insert_mode(&mut model);
        model.agent.set_prompt("/provide");

        submit(&mut model);
        assert!(!model.provider_login.is_open());
        assert_eq!(model.agent.prompt(), "/provide");
        assert!(model.agent.session().run().is_none());

        command_quick_fill(&mut model);
        assert_eq!(model.agent.prompt(), "/provider");
        submit(&mut model);
        assert!(model.provider_login.is_open());
        assert_eq!(input_context(&model), Some(Context::ProviderLogin));
        assert_eq!(model.agent.prompt(), "");
        assert_eq!(model.agent.command_state().selected(), None);
        assert!(model.context_stack.is_empty());
        assert!(model.agent.session().run().is_none());

        crate::provider_login::back_from_command(&mut model);
        assert_eq!(input_context(&model), Some(Context::AgentChatInsert));
        assert_eq!(model.agent.prompt(), "");

        model.agent.set_prompt("/unknown");
        handle_input(&mut model, TextInputEvent::DeleteBackward);
        submit(&mut model);
        assert_eq!(model.agent.prompt(), "/unknow");
        assert!(model.agent.session().run().is_none());
        assert!(model.notifications.current().is_none());
    }

    #[test]
    fn navigation_opens_model_selector_without_starting_a_run() {
        let directory = tempfile::tempdir().unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model.model_catalogs = Some(crate::test_utils::model_catalog_store().0);
        model
            .agent
            .set_provider_metadata("openai".to_string(), None);
        model.tools.active_tool = Some(ToolKind::Agent);
        model.tools.visibility = Visibility::Displayed;
        focus_panel_input(&mut model);
        enter_insert_mode(&mut model);
        model.agent.set_prompt("/");

        command_next(&mut model);
        command_next(&mut model);
        assert_eq!(model.agent.prompt(), "/model");
        assert_eq!(
            model.agent.command_state().selected(),
            Some(crate::agent::resolve("/model").unwrap())
        );
        submit(&mut model);
        assert!(model.agent.session().run().is_none());
        assert!(model.modal.is_active(Context::ModelSelector));
        assert_eq!(input_context(&model), Some(Context::ModelSelector));
        assert_eq!(model.agent.prompt(), "");
        assert_eq!(model.agent.command_state().selected(), None);
        assert!(model.context_stack.is_empty());
        assert!(model.notifications.current().is_none());
    }

    #[test]
    fn slash_logout_opens_provider_logout_without_starting_a_run() {
        let directory = tempfile::tempdir().unwrap();
        let (store, _storage_directory) = crate::test_utils::provider_credential_store();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model.provider_credentials = Some(store);
        model.tools.active_tool = Some(ToolKind::Agent);
        model.tools.visibility = Visibility::Displayed;
        focus_panel_input(&mut model);
        enter_insert_mode(&mut model);
        model.agent.set_prompt("/logout");

        submit(&mut model);

        assert!(model.agent.session().run().is_none());
        assert!(model.modal.is_active(Context::ProviderLogout));
        assert_eq!(input_context(&model), Some(Context::ProviderLogout));
        assert_eq!(model.agent.prompt(), "");
        assert!(model.context_stack.is_empty());
    }

    #[test]
    fn inline_slash_command_resumes_the_agent_dialog() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        open_file(&mut model, &path);
        open(&mut model);
        assert!(model.modal.is_active(Context::AgentChatDialog));
        assert_eq!(input_context(&model), Some(Context::AgentChatDialog));
        assert!(model.context_stack.is_empty());
        model.agent.set_prompt("/provider");
        command_quick_fill(&mut model);

        submit(&mut model);
        assert!(model.provider_login.is_open());
        assert_eq!(input_context(&model), Some(Context::ProviderLogin));
        assert_eq!(model.agent.prompt(), "");
        assert!(model.context_stack.is_empty());
        assert!(model.agent.session().run().is_none());

        crate::provider_login::back_from_command(&mut model);
        assert!(model.agent.dialog_open());
        assert_eq!(input_context(&model), Some(Context::AgentChatDialog));
        assert!(model.context_stack.is_empty());
    }

    #[test]
    fn panel_preserves_the_same_editable_draft() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        open_file(&mut model, &path);
        model.agent.set_prompt("explain @main.rs");

        model
            .agent
            .dispatch(crate::agent::AgentUiAction::OpenDialog {
                context: crate::agent::context::editor_context(&model),
            });
        model
            .agent
            .dispatch(crate::agent::AgentUiAction::PreparePanel);
        assert_eq!(model.agent.prompt(), "explain @main.rs");

        model.agent.handle_input_event(TextInputEvent::Insert('?'));
        model
            .agent
            .dispatch(crate::agent::AgentUiAction::OpenDialog {
                context: crate::agent::context::editor_context(&model),
            });
        assert_eq!(model.agent.prompt(), "explain @main.rs?");
    }

    #[test]
    fn at_completion_ranks_the_current_buffer_and_accepts_before_submission() {
        let directory = tempfile::tempdir().unwrap();
        for name in ["alpha.rs", "main.rs", "z.rs"] {
            std::fs::write(directory.path().join(name), "fn main() {}\n").unwrap();
        }
        let path = directory.path().join("main.rs");
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        open_file(&mut model, &path);
        let manager = MessageManager::default();
        open(&mut model);

        assert!(handle_input(&mut model, TextInputEvent::Insert('@')).is_none());
        let references = model.agent.file_references().unwrap();
        assert_eq!(references.entries.len(), 1);
        assert_eq!(references.entries[0].display, "main.rs");
        assert_eq!(references.selected, Some(0));

        let scan = handle_input(&mut model, TextInputEvent::Insert('a')).unwrap();
        let filter = perform(&manager, &mut model, scan).unwrap();
        assert!(perform(&manager, &mut model, filter).is_none());
        let references = model.agent.file_references().unwrap();
        assert_eq!(references.entries[0].display, "main.rs");
        assert!(
            references
                .entries
                .iter()
                .any(|entry| entry.display == "alpha.rs")
        );
        command_next(&mut model);
        assert_eq!(model.agent.file_references().unwrap().selected, Some(1));
        crate::agent::commands::command_previous(&mut model);
        assert_eq!(model.agent.file_references().unwrap().selected, Some(0));

        assert!(handle_general_action(&mut model, GeneralAction::Activate).is_none());
        assert_eq!(model.agent.prompt(), "@main.rs ");
        assert!(model.agent.session().run().is_none());
        assert!(!model.agent.file_references_active());

        let effect = handle_general_action(&mut model, GeneralAction::Activate).unwrap();
        assert!(model.agent.session().is_running());
        assert_eq!(model.agent.prompt(), "");
        perform(&manager, &mut model, effect);
        assert_eq!(model.agent.session().messages()[0].text, "@main.rs");
    }

    #[test]
    fn completion_escape_preserves_text_and_email_at_signs_stay_plain() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("main.rs"), "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        let manager = MessageManager::default();
        open(&mut model);

        for character in "mail user@example.com".chars() {
            assert!(handle_input(&mut model, TextInputEvent::Insert(character)).is_none());
        }
        assert!(!model.agent.file_references_active());
        model.agent.set_prompt("");

        assert!(handle_input(&mut model, TextInputEvent::Insert('@')).is_none());
        assert!(model.agent.file_references_active());
        assert!(model.agent.file_references().unwrap().entries.is_empty());
        handle_general_action(&mut model, GeneralAction::Back);
        assert!(!model.agent.file_references_active());
        assert!(model.agent.dialog_open());
        assert_eq!(model.agent.prompt(), "@");

        let effect = handle_input(&mut model, TextInputEvent::Insert('m')).unwrap();
        let filter = perform(&manager, &mut model, effect).unwrap();
        perform(&manager, &mut model, filter);
        assert_eq!(
            model.agent.file_references().unwrap().entries[0].display,
            "main.rs"
        );
        handle_general_action(&mut model, GeneralAction::Back);
        handle_general_action(&mut model, GeneralAction::Back);
        assert!(!model.agent.dialog_open());
        assert_eq!(model.agent.prompt(), "@m");
    }

    #[test]
    fn enter_submits_literal_reference_when_no_candidate_matches() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("main.rs"), "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        let manager = MessageManager::default();
        open(&mut model);

        for character in "ping @nonexistent".chars() {
            let mut effect = handle_input(&mut model, TextInputEvent::Insert(character));
            while let Some(request) = effect {
                effect = perform(&manager, &mut model, request);
            }
        }
        let references = model.agent.file_references().unwrap();
        assert_eq!(references.status, crate::agent::FileReferenceStatus::Ready);
        assert!(references.entries.is_empty());

        let effect = handle_general_action(&mut model, GeneralAction::Activate).unwrap();
        assert!(model.agent.session().is_running());
        assert_eq!(model.agent.prompt(), "");
        perform(&manager, &mut model, effect);
        assert_eq!(
            model.agent.session().messages()[0].text,
            "ping @nonexistent"
        );
    }

    #[test]
    fn enter_during_loading_submits_and_rejects_the_late_scan() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("main.rs"), "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        let manager = MessageManager::default();
        open(&mut model);

        assert!(handle_input(&mut model, TextInputEvent::Insert('@')).is_none());
        let pending_scan = handle_input(&mut model, TextInputEvent::Insert('m')).unwrap();
        let submission = handle_general_action(&mut model, GeneralAction::Activate).unwrap();
        assert!(model.agent.session().is_running());
        assert!(perform(&manager, &mut model, pending_scan).is_none());
        perform(&manager, &mut model, submission);
        assert_eq!(model.agent.session().messages()[0].text, "@m");
    }

    #[test]
    fn failed_begin_preserves_the_prompt() {
        let mut model = Model::default();
        model
            .agent
            .session_mut()
            .begin("active".to_string())
            .unwrap();
        model.agent.set_prompt("next");

        assert!(
            model
                .agent
                .runtime_mut()
                .begin("next".to_string(), None, 123)
                .is_none()
        );
        assert_eq!(model.agent.prompt(), "next");
    }

    #[test]
    fn dialog_starts_empty_and_preserves_the_draft_across_close_and_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "first\nsecond").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        open_file(&mut model, &path);
        model
            .editor
            .active_editor()
            .unwrap()
            .move_cursor_to(editor::DocumentPosition {
                line: 1,
                character: 0,
            })
            .unwrap();

        open(&mut model);
        assert_eq!(model.agent.prompt(), "");
        handle_input(&mut model, TextInputEvent::Insert('?'));
        assert_eq!(model.agent.prompt(), "?");
        close(&mut model);
        open(&mut model);
        assert_eq!(model.agent.prompt(), "?");

        handle_input(&mut model, TextInputEvent::DeleteBackward);
        close(&mut model);
        open(&mut model);
        assert_eq!(model.agent.prompt(), "");
    }

    #[test]
    fn prompt_cursor_moves_and_inserts_at_unicode_boundaries() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "first\nsecond").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        open_file(&mut model, &path);
        open(&mut model);
        model.agent.set_prompt("main.rs:1");

        handle_input(
            &mut model,
            TextInputEvent::Cursor(crate::component::text_input::TextCursorMovement::Left),
        );
        handle_input(
            &mut model,
            TextInputEvent::Cursor(crate::component::text_input::TextCursorMovement::Left),
        );
        handle_input(&mut model, TextInputEvent::Insert('界'));
        assert_eq!(model.agent.prompt(), "main.rs界:1");
        handle_input(&mut model, TextInputEvent::DeleteBackward);
        assert_eq!(model.agent.prompt(), "main.rs:1");
        handle_input(&mut model, TextInputEvent::Insert('X'));
        assert_eq!(model.agent.prompt(), "main.rsX:1");
        handle_input(
            &mut model,
            TextInputEvent::Cursor(crate::component::text_input::TextCursorMovement::Right),
        );
        handle_input(&mut model, TextInputEvent::Insert('Y'));
        assert_eq!(model.agent.prompt(), "main.rsX:Y1");
    }

    #[test]
    fn streaming_continues_while_hidden_and_panel_toggle_preserves_focus() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        open_file(&mut model, &path);
        let manager = MessageManager::default();
        open(&mut model);
        model.agent.set_prompt("main.rs:1");
        let effect = submit(&mut model).unwrap();
        assert!(model.agent.session().is_running());
        close(&mut model);
        perform(&manager, &mut model, effect);

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert_eq!(model.agent.session().messages().len(), 2);
        assert_eq!(
            model.agent.session().messages()[1].text,
            "Test response to: main.rs:1"
        );
        toggle_panel(&mut model);
        assert_eq!(model.tools.active_tool, Some(ToolKind::Agent));
        assert_eq!(
            model.current_focus,
            crate::data_object::FocusTarget::ToolsPanel
        );
        assert_eq!(input_context(&model), Some(Context::AgentChat));
        toggle_panel(&mut model);
        assert_eq!(model.current_focus, crate::data_object::FocusTarget::Editor);
        assert_ne!(input_context(&model), Some(Context::AgentChat));

        open(&mut model);
        assert_eq!(model.agent.prompt(), "");
        assert_eq!(model.agent.session().messages().len(), 2);
    }

    #[test]
    fn consecutive_prompts_share_session_history_and_advance_run_id() {
        #[derive(Debug)]
        struct RecordedRequest {
            prompt: String,
            history: Vec<ProviderMessage>,
        }

        #[derive(Debug)]
        struct HistoryProvider {
            requests: Arc<std::sync::Mutex<Vec<RecordedRequest>>>,
        }

        impl AgentProvider for HistoryProvider {
            fn stream<'a>(
                &'a self,
                request: AgentRequest,
                mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
            ) -> std::pin::Pin<
                Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>,
            > {
                Box::pin(async move {
                    let answer = format!("answer: {}", request.prompt);
                    self.requests.lock().unwrap().push(RecordedRequest {
                        prompt: request.prompt,
                        history: request.history,
                    });
                    on_event(AgentEvent::TextDelta(answer));
                    on_event(AgentEvent::Complete);
                    Ok(())
                })
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model.agent.set_provider(Arc::new(HistoryProvider {
            requests: requests.clone(),
        }));
        open_file(&mut model, &path);
        open(&mut model);
        let manager = MessageManager::default();
        let session_id = model.agent.session().id().clone();

        model.agent.set_prompt("first question");
        let effect = submit(&mut model).unwrap();
        perform(&manager, &mut model, effect);
        let first_run = model.agent.session().run().unwrap().id;

        model.agent.set_prompt("second question");
        let effect = submit(&mut model).unwrap();
        perform(&manager, &mut model, effect);

        assert_eq!(model.agent.session().id(), &session_id);
        assert_eq!(
            model.agent.session().run().unwrap().id,
            eggplant_agent::RunId(first_run.0 + 1)
        );
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].prompt, "first question");
        assert!(requests[0].history.is_empty());
        assert_eq!(requests[1].prompt, "second question");
        assert_eq!(
            requests[1].history,
            vec![
                ProviderMessage::user("first question".to_string()),
                ProviderMessage::assistant("answer: first question".to_string(), Vec::new()),
            ]
        );
    }

    #[test]
    fn provider_failure_is_recorded_as_session_data() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        open_file(&mut model, &path);
        let manager = MessageManager::default();
        open(&mut model);
        for _ in 0..model.agent.prompt().chars().count() {
            handle_input(&mut model, TextInputEvent::DeleteBackward);
        }
        for character in "fail".chars() {
            model
                .agent
                .handle_input_event(TextInputEvent::Insert(character));
        }
        let effect = submit(&mut model).unwrap();
        perform(&manager, &mut model, effect);

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Failed("injected provider failure".to_string())
        );
        assert_eq!(model.agent.session().messages().len(), 2);
        assert_eq!(
            model.agent.session().messages()[1].parts(),
            &[eggplant_agent::MessagePart::Error(
                "injected provider failure".to_string()
            )]
        );
    }

    #[test]
    fn finalized_test_run_is_queryable_through_the_injected_store() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let (store, _storage_directory) = crate::test_utils::session_store();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model.agent.set_session_store(store.clone());
        open_file(&mut model, &path);
        let manager = MessageManager::default();
        open(&mut model);
        model.agent.set_prompt("persist this prompt");
        let effect = submit(&mut model).unwrap();

        if let Some(storage) = perform(&manager, &mut model, effect) {
            perform(&manager, &mut model, storage);
        }

        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let recent = store
                    .recent_sessions(eggplant_agent_storage::RecentQuery::default())
                    .await
                    .unwrap();
                assert_eq!(recent.sessions.len(), 1);
                assert_eq!(recent.sessions[0].id, model.agent.session().id().clone());
                let transcript = store
                    .transcript(
                        model.agent.session().id().clone(),
                        eggplant_agent_storage::TranscriptQuery::default(),
                    )
                    .await
                    .unwrap();
                assert_eq!(transcript.messages.len(), 2);
                assert_eq!(transcript.messages[0].role, MessageRole::User);
                assert_eq!(transcript.messages[1].role, MessageRole::Assistant);
                assert!(transcript.messages[1].text.contains("Test response"));
                assert_eq!(transcript.runs[0].provider, "test");
                assert!(
                    transcript.runs[0]
                        .editor_context
                        .as_ref()
                        .is_some_and(|context| context.contains("buffer_id"))
                );
            });
    }

    #[derive(Debug)]
    struct FailingStore;

    impl eggplant_agent_storage::SessionStore for FailingStore {
        fn finalize_run<'a>(
            &'a self,
            _run: eggplant_agent_storage::FinalizedRun,
            _cancellation: CancellationToken,
        ) -> eggplant_agent_storage::StoreFuture<'a, ()> {
            Box::pin(async {
                Err(eggplant_agent_storage::StorageError::Backend(
                    "disk full".to_string(),
                ))
            })
        }

        fn recent_sessions<'a>(
            &'a self,
            _query: eggplant_agent_storage::RecentQuery,
        ) -> eggplant_agent_storage::StoreFuture<'a, eggplant_agent_storage::RecentPage> {
            Box::pin(async {
                Err(eggplant_agent_storage::StorageError::Backend(
                    "disk full".to_string(),
                ))
            })
        }

        fn transcript<'a>(
            &'a self,
            _session_id: eggplant_agent::SessionId,
            _query: eggplant_agent_storage::TranscriptQuery,
        ) -> eggplant_agent_storage::StoreFuture<'a, eggplant_agent_storage::TranscriptPage>
        {
            Box::pin(async {
                Err(eggplant_agent_storage::StorageError::Backend(
                    "disk full".to_string(),
                ))
            })
        }

        fn search<'a>(
            &'a self,
            _query: eggplant_agent_storage::SearchQuery,
        ) -> eggplant_agent_storage::StoreFuture<'a, eggplant_agent_storage::SearchPage> {
            Box::pin(async {
                Err(eggplant_agent_storage::StorageError::Backend(
                    "disk full".to_string(),
                ))
            })
        }
    }

    #[test]
    fn finalization_failure_is_a_warning_not_a_provider_failure() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model.agent.set_session_store(Arc::new(FailingStore));
        open_file(&mut model, &path);
        let manager = MessageManager::default();
        open(&mut model);
        model.agent.set_prompt("persist this prompt");
        let effect = submit(&mut model).unwrap();

        if let Some(storage) = perform(&manager, &mut model, effect) {
            perform(&manager, &mut model, storage);
        }

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert!(
            model
                .agent
                .storage_error()
                .is_some_and(|error| error.contains("disk full"))
        );
    }

    #[test]
    fn interrupt_preserves_partial_state_and_rejects_late_deltas() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        open_file(&mut model, &path);
        let manager = MessageManager::default();
        open(&mut model);
        model.agent.set_prompt("cancel this prompt");
        let effect = submit(&mut model).unwrap();
        close(&mut model);
        open(&mut model);
        interrupt(&mut model);
        perform(&manager, &mut model, effect);

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Cancelled
        );
        assert_eq!(model.agent.session().messages().len(), 1);
        assert_eq!(model.agent.session().messages()[0].role, MessageRole::User);
    }

    #[test]
    fn injected_provider_uses_the_shared_session_and_cancellation_token() {
        #[derive(Debug)]
        struct ScriptedProvider;

        impl AgentProvider for ScriptedProvider {
            fn stream<'a>(
                &'a self,
                request: AgentRequest,
                mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
            ) -> std::pin::Pin<
                Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>,
            > {
                Box::pin(async move {
                    if !request.cancellation.is_cancelled() {
                        on_event(AgentEvent::TextDelta("provider: ".to_string()));
                        on_event(AgentEvent::TextDelta(request.prompt));
                        on_event(AgentEvent::Complete);
                    }
                    Ok(())
                })
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model.agent.set_provider(Arc::new(ScriptedProvider));
        open_file(&mut model, &path);
        let manager = MessageManager::default();
        open(&mut model);
        model.agent.set_prompt("first prompt");
        let effect = submit(&mut model).unwrap();
        perform(&manager, &mut model, effect);
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert_eq!(model.agent.session().messages().len(), 2);
        assert!(
            model.agent.session().messages()[1]
                .text
                .starts_with("provider: ")
        );

        close(&mut model);
        open(&mut model);
        model.agent.set_prompt("second prompt");
        let effect = submit(&mut model).unwrap();
        interrupt(&mut model);
        perform(&manager, &mut model, effect);
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Cancelled
        );
        assert_eq!(model.agent.session().messages().len(), 3);
    }

    #[test]
    fn provider_tool_calls_execute_and_continue_with_tool_history() {
        #[derive(Debug)]
        struct ToolCallingProvider {
            seen: Arc<std::sync::Mutex<Vec<ProviderMessage>>>,
        }

        impl AgentProvider for ToolCallingProvider {
            fn stream<'a>(
                &'a self,
                request: AgentRequest,
                mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
            ) -> std::pin::Pin<
                Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>,
            > {
                Box::pin(async move {
                    if request.history.is_empty() {
                        on_event(AgentEvent::ToolCalls(vec![eggplant_agent::ToolCall {
                            id: "read-1".to_string(),
                            name: "read".to_string(),
                            arguments: r#"{"path":"main.rs","limit":1}"#.to_string(),
                        }]));
                        on_event(AgentEvent::Complete);
                    } else {
                        self.seen.lock().unwrap().extend(request.history.clone());
                        on_event(AgentEvent::TextDelta("read complete".to_string()));
                        on_event(AgentEvent::Complete);
                    }
                    Ok(())
                })
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "hello").unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model
            .agent
            .set_provider(Arc::new(ToolCallingProvider { seen: seen.clone() }));
        open_file(&mut model, &path);
        let manager = MessageManager::default();
        open(&mut model);
        model.agent.set_prompt("read main.rs");
        let effect = submit(&mut model).unwrap();
        perform_to_completion(&manager, &mut model, effect);

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert_eq!(model.agent.session().tool_events().len(), 1);
        let event = &model.agent.session().tool_events()[0];
        assert_eq!(event.name, "read");
        let result = event.result().unwrap();
        assert_eq!(result.status, ToolResultStatus::Success);
        assert!(result.content.contains("hello"));
        assert_eq!(model.agent.session().messages()[1].text, "read complete");
        assert!(
            seen.lock()
                .unwrap()
                .iter()
                .any(|message| message.role == eggplant_agent::ProviderMessageRole::Tool)
        );
    }

    #[test]
    fn exclusive_batch_returns_corrective_results_without_mutating_or_failing_the_run() {
        #[derive(Debug)]
        struct BatchedMutationProvider {
            follow_up: Arc<std::sync::Mutex<Vec<ProviderMessage>>>,
        }

        impl AgentProvider for BatchedMutationProvider {
            fn stream<'a>(
                &'a self,
                request: AgentRequest,
                mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
            ) -> std::pin::Pin<
                Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>,
            > {
                Box::pin(async move {
                    if request.history.is_empty() {
                        on_event(AgentEvent::ToolCalls(vec![
                            eggplant_agent::ToolCall {
                                id: "read-1".to_string(),
                                name: "read".to_string(),
                                arguments: r#"{"path":"main.rs"}"#.to_string(),
                            },
                            eggplant_agent::ToolCall {
                                id: "create-1".to_string(),
                                name: "create".to_string(),
                                arguments: r#"{"path":"new.txt","content":"must not exist"}"#
                                    .to_string(),
                            },
                        ]));
                        on_event(AgentEvent::Complete);
                    } else {
                        *self.follow_up.lock().unwrap() = request.history;
                        on_event(AgentEvent::TextDelta("corrected".to_string()));
                        on_event(AgentEvent::Complete);
                    }
                    Ok(())
                })
            }
        }

        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("main.rs"), "hello").unwrap();
        let follow_up = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model.agent.set_provider(Arc::new(BatchedMutationProvider {
            follow_up: follow_up.clone(),
        }));
        let manager = MessageManager::default();
        open(&mut model);
        model.agent.set_prompt("read then create");
        let effect = submit(&mut model).unwrap();

        perform_to_completion(&manager, &mut model, effect);

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert_eq!(model.agent.session().messages()[1].text, "corrected");
        assert!(!directory.path().join("new.txt").exists());
        let events = model.agent.session().tool_events();
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0].result().unwrap().status,
            ToolResultStatus::Success
        );
        let create = events[1].result().unwrap();
        assert_eq!(create.status, ToolResultStatus::Error);
        assert!(create.content.contains("only call"));
        assert_eq!(
            follow_up
                .lock()
                .unwrap()
                .iter()
                .filter(|message| message.role == eggplant_agent::ProviderMessageRole::Tool)
                .count(),
            2
        );
    }

    #[derive(Debug)]
    struct WriteProvider {
        call: eggplant_agent::ToolCall,
        read_after: bool,
        requests: Arc<std::sync::atomic::AtomicUsize>,
        seen: Arc<std::sync::Mutex<Vec<ProviderMessage>>>,
    }

    impl WriteProvider {
        fn new(
            call: eggplant_agent::ToolCall,
            read_after: bool,
        ) -> (
            Self,
            Arc<std::sync::Mutex<Vec<ProviderMessage>>>,
            Arc<std::sync::atomic::AtomicUsize>,
        ) {
            let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
            (
                Self {
                    call,
                    read_after,
                    requests: requests.clone(),
                    seen: seen.clone(),
                },
                seen,
                requests,
            )
        }
    }

    impl AgentProvider for WriteProvider {
        fn stream<'a>(
            &'a self,
            request: AgentRequest,
            mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>,
        > {
            Box::pin(async move {
                let round = self
                    .requests
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if round == 0 {
                    on_event(AgentEvent::ToolCalls(vec![self.call.clone()]));
                } else {
                    self.seen.lock().unwrap().extend(request.history.clone());
                    if round == 1 && self.read_after {
                        let path = serde_json::from_str::<serde_json::Value>(&self.call.arguments)
                            .ok()
                            .and_then(|value| value["path"].as_str().map(str::to_string))
                            .unwrap_or_default();
                        on_event(AgentEvent::ToolCalls(vec![eggplant_agent::ToolCall {
                            id: "read-after-write".to_string(),
                            name: "read".to_string(),
                            arguments: serde_json::json!({"path": path}).to_string(),
                        }]));
                    } else {
                        on_event(AgentEvent::TextDelta("write resolved".to_string()));
                    }
                }
                on_event(AgentEvent::Complete);
                Ok(())
            })
        }
    }

    #[derive(Debug)]
    struct ToolSequenceProvider {
        calls: Vec<eggplant_agent::ToolCall>,
        requests: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl ToolSequenceProvider {
        fn new(
            calls: Vec<eggplant_agent::ToolCall>,
        ) -> (Self, Arc<std::sync::atomic::AtomicUsize>) {
            let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            (
                Self {
                    calls,
                    requests: requests.clone(),
                },
                requests,
            )
        }
    }

    impl AgentProvider for ToolSequenceProvider {
        fn stream<'a>(
            &'a self,
            _request: AgentRequest,
            mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>,
        > {
            Box::pin(async move {
                let round = self
                    .requests
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                match self.calls.get(round) {
                    Some(call) => on_event(AgentEvent::ToolCalls(vec![call.clone()])),
                    None => on_event(AgentEvent::TextDelta("mutations resolved".to_string())),
                }
                on_event(AgentEvent::Complete);
                Ok(())
            })
        }
    }

    fn write_call(model: &Model, buffer_id: editor::BufferId) -> eggplant_agent::ToolCall {
        let snapshot = model.editor.buffer_text_snapshot(buffer_id).unwrap();
        let root = model.workspace.as_ref().unwrap().root();
        let path = model.editor.buffer_path(buffer_id).unwrap();
        let relative = path.strip_prefix(root).unwrap();
        eggplant_agent::ToolCall {
            id: "write-1".to_string(),
            name: "edit".to_string(),
            arguments: serde_json::json!({
                "buffer_id": buffer_id.as_raw(),
                "path": relative,
                "expected_revision": snapshot.revision,
                "old_text": "before",
                "new_text": "after",
            })
            .to_string(),
        }
    }

    fn begin_write(model: &mut Model) -> Vec<editor::BufferId> {
        let manager = MessageManager::default();
        open(model);
        model.agent.set_prompt("write main.rs");
        let effect = submit(model).unwrap();
        let effect = perform(&manager, model, effect).expect("automatic mutation effects");
        let saves = perform_resolution(model, effect);
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        saves
    }

    fn perform_resolution(model: &mut Model, effect: Effect) -> Vec<editor::BufferId> {
        match effect {
            Effect::Save(request) => vec![request.buffer_id()],
            Effect::Feature(request) => MessageManager::default()
                .update(model, request.perform())
                .into_iter()
                .flat_map(|effect| perform_resolution(model, effect))
                .collect(),
            Effect::Batch(effects) => effects
                .into_iter()
                .flat_map(|effect| perform_resolution(model, effect))
                .collect(),
            Effect::OpenDocument(_) => Vec::new(),
        }
    }

    #[test]
    fn write_executes_automatically_and_resumes_with_an_undoable_edit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "before").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        let buffer = open_file(&mut model, &path);
        let (provider, seen, requests) = WriteProvider::new(write_call(&model, buffer), false);
        model.agent.set_provider(Arc::new(provider));

        let saves = begin_write(&mut model);

        assert_eq!(saves, vec![buffer]);
        assert_eq!(
            model.editor.buffer_text_snapshot(buffer).unwrap().text,
            "after"
        );
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 2);
        assert!(
            model
                .modal
                .is_active(crate::data_object::Context::AgentChatDialog)
        );
        assert!(seen.lock().unwrap().iter().any(|message| {
            message.role == eggplant_agent::ProviderMessageRole::Tool
                && message.content.contains("not claimed to be saved")
        }));
    }

    #[test]
    fn provider_retry_after_write_does_not_repeat_the_mutation() {
        #[derive(Debug)]
        struct RetryAfterWriteProvider {
            call: eggplant_agent::ToolCall,
            requests: Arc<std::sync::atomic::AtomicUsize>,
            seen: Arc<std::sync::Mutex<Vec<ProviderMessage>>>,
        }

        impl AgentProvider for RetryAfterWriteProvider {
            fn stream<'a>(
                &'a self,
                request: AgentRequest,
                mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
            ) -> std::pin::Pin<
                Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>,
            > {
                Box::pin(async move {
                    let attempt = self
                        .requests
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    match attempt {
                        0 => {
                            on_event(AgentEvent::ToolCalls(vec![self.call.clone()]));
                            on_event(AgentEvent::Complete);
                            Ok(())
                        }
                        1 => {
                            self.seen.lock().unwrap().extend(request.history.clone());
                            on_event(AgentEvent::TextDelta("partial follow-up".to_string()));
                            Err(eggplant_agent::AgentError::transport(
                                "temporary stream failure",
                            ))
                        }
                        _ => {
                            self.seen.lock().unwrap().extend(request.history.clone());
                            on_event(AgentEvent::TextDelta("write resolved".to_string()));
                            on_event(AgentEvent::Complete);
                            Ok(())
                        }
                    }
                })
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "before").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model
            .agent
            .runtime_mut()
            .set_retry_executor(crate::agent::retry_executor(eggplant_agent::RetryPolicy {
                base_delay: std::time::Duration::ZERO,
                max_delay: std::time::Duration::ZERO,
                ..eggplant_agent::RetryPolicy::default()
            }));
        let buffer = open_file(&mut model, &path);
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        model.agent.set_provider(Arc::new(RetryAfterWriteProvider {
            call: write_call(&model, buffer),
            requests: requests.clone(),
            seen: seen.clone(),
        }));

        let saves = begin_write(&mut model);

        assert_eq!(saves, vec![buffer]);
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 3);
        assert_eq!(model.agent.session().tool_events().len(), 1);
        assert_eq!(model.agent.session().messages().len(), 3);
        assert_eq!(
            model.agent.session().messages()[1].text,
            "partial follow-up"
        );
        assert_eq!(model.agent.session().messages()[2].text, "write resolved");
        assert_eq!(
            model.editor.buffer_text_snapshot(buffer).unwrap().text,
            "after"
        );
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert!(seen.lock().unwrap().iter().any(|message| {
            message.role == eggplant_agent::ProviderMessageRole::Tool
                && message.content.contains("Applied exact replacement")
        }));
    }

    #[test]
    fn consecutive_create_and_write_rounds_execute_without_interaction() {
        let directory = tempfile::tempdir().unwrap();
        let main_path = directory.path().join("main.rs");
        let created_path = directory.path().join("nested/numbers.py");
        std::fs::write(&main_path, "before").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        let main = open_file(&mut model, &main_path);
        let create = eggplant_agent::ToolCall {
            id: "create-1".to_string(),
            name: "create".to_string(),
            arguments: serde_json::json!({
                "path": "nested/numbers.py",
                "content": "print('numbers')\n",
            })
            .to_string(),
        };
        let (provider, requests) =
            ToolSequenceProvider::new(vec![create, write_call(&model, main)]);
        model.agent.set_provider(Arc::new(provider));

        let saves = begin_write(&mut model);

        let created = model
            .editor
            .file_buffer_ids()
            .into_iter()
            .find(|buffer| model.editor.buffer_path(*buffer) == Some(created_path.as_path()))
            .expect("created buffer");
        assert_eq!(saves.len(), 2);
        assert!(saves.contains(&created));
        assert!(saves.contains(&main));
        assert_eq!(
            model.editor.buffer_text_snapshot(created).unwrap().text,
            "print('numbers')\n"
        );
        assert_eq!(
            model.editor.buffer_text_snapshot(main).unwrap().text,
            "after"
        );
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 3);
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
    }

    #[test]
    fn consecutive_file_creation_does_not_reuse_stale_jump_positions() {
        let directory = tempfile::tempdir().unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        let calls = ["first.ts", "second.ts"]
            .into_iter()
            .enumerate()
            .map(|(index, path)| eggplant_agent::ToolCall {
                id: format!("create-{index}"),
                name: "create".to_string(),
                arguments: serde_json::json!({
                    "path": path,
                    "content": "x".repeat(446),
                })
                .to_string(),
            })
            .collect();
        let (provider, requests) = ToolSequenceProvider::new(calls);
        model.agent.set_provider(Arc::new(provider));

        let saves = begin_write(&mut model);

        assert_eq!(saves.len(), 2);
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 3);
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
    }

    #[test]
    fn read_then_write_supports_a_closed_file_and_restores_the_active_buffer() {
        let directory = tempfile::tempdir().unwrap();
        let target_path = directory.path().join("pyproject.toml");
        let other_path = directory.path().join("other.txt");
        std::fs::write(&target_path, "before").unwrap();
        std::fs::write(&other_path, "other").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        let other = open_file(&mut model, &other_path);
        let read = eggplant_agent::ToolCall {
            id: "read-closed".to_string(),
            name: "read".to_string(),
            arguments: r#"{"path":"pyproject.toml"}"#.to_string(),
        };
        let write = eggplant_agent::ToolCall {
            id: "write-closed".to_string(),
            name: "edit".to_string(),
            arguments: serde_json::json!({
                "path": "pyproject.toml",
                "old_text": "before",
                "new_text": "after",
            })
            .to_string(),
        };
        let (provider, requests) = ToolSequenceProvider::new(vec![read, write]);
        model.agent.set_provider(Arc::new(provider));

        let saves = begin_write(&mut model);

        let target = model
            .editor
            .file_buffer_ids()
            .into_iter()
            .find(|buffer| model.editor.buffer_path(*buffer) == Some(target_path.as_path()))
            .expect("workspace edit opened the target");
        assert_eq!(saves, vec![target]);
        assert_eq!(model.editor.active_buffer(), Some(other));
        assert_eq!(
            model.editor.buffer_text_snapshot(target).unwrap().text,
            "after"
        );
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 3);
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
    }

    #[test]
    fn cancellation_before_mutation_completion_does_not_mutate_or_resume() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "before").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        let (session_store, _storage_directory) = crate::test_utils::session_store();
        model.agent.set_session_store(session_store);
        let buffer = open_file(&mut model, &path);
        let (provider, _seen, requests) = WriteProvider::new(write_call(&model, buffer), false);
        model.agent.set_provider(Arc::new(provider));
        open(&mut model);
        model.agent.set_prompt("write main.rs");
        let effect = submit(&mut model).unwrap();
        let Effect::Feature(request) = effect else {
            panic!("expected provider effect");
        };
        let completion = request.perform();

        let storage = interrupt(&mut model).unwrap();
        perform(&MessageManager::default(), &mut model, storage);
        let manager = MessageManager::default();
        if let Some(effect) = manager.update(&mut model, completion) {
            assert!(perform_resolution(&mut model, effect).is_empty());
        }

        assert_eq!(
            model.editor.buffer_text_snapshot(buffer).unwrap().text,
            "before"
        );
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Cancelled
        );
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn stale_revision_returns_a_conflict_without_overwriting_user_text() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "before").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        let buffer = open_file(&mut model, &path);
        let (provider, seen, _requests) = WriteProvider::new(write_call(&model, buffer), false);
        model.agent.set_provider(Arc::new(provider));
        open(&mut model);
        model.agent.set_prompt("write main.rs");
        let effect = submit(&mut model).unwrap();
        let Effect::Feature(request) = effect else {
            panic!("expected provider effect");
        };
        let completion = request.perform();
        model.editor.enter_insert_mode();
        model
            .editor
            .active_editor()
            .unwrap()
            .insert_text("user ")
            .unwrap();
        model.editor.enter_normal_mode();

        let effect = MessageManager::default()
            .update(&mut model, completion)
            .expect("mutation result and resume");
        assert!(perform_resolution(&mut model, effect).is_empty());

        assert_eq!(
            model.editor.buffer_text_snapshot(buffer).unwrap().text,
            "user before"
        );
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert_eq!(
            model.agent.session().tool_events()[0]
                .result()
                .unwrap()
                .status,
            ToolResultStatus::Error
        );
        assert!(seen.lock().unwrap().iter().any(|message| {
            message.role == eggplant_agent::ProviderMessageRole::Tool
                && message.content.contains("revision")
        }));
    }

    #[test]
    fn inactive_write_saves_by_id_and_follow_up_reads_fresh_text() {
        let directory = tempfile::tempdir().unwrap();
        let first_path = directory.path().join("first.txt");
        let second_path = directory.path().join("second.txt");
        std::fs::write(&first_path, "before").unwrap();
        std::fs::write(&second_path, "second").unwrap();
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        let first = open_file(&mut model, &first_path);
        let second = open_file(&mut model, &second_path);
        let (provider, seen, requests) = WriteProvider::new(write_call(&model, first), true);
        model.agent.set_provider(Arc::new(provider));
        let saves = begin_write(&mut model);

        assert_eq!(saves, vec![first]);
        assert_eq!(model.editor.active_buffer(), Some(second));
        assert_eq!(
            model.editor.buffer_text_snapshot(first).unwrap().text,
            "after"
        );
        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 3);
        assert!(seen.lock().unwrap().iter().any(|message| {
            message.role == eggplant_agent::ProviderMessageRole::Tool
                && message.content.contains("1:after")
        }));
    }

    #[derive(Debug)]
    struct QueuedCallProvider {
        fail: bool,
        requests: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl AgentProvider for QueuedCallProvider {
        fn stream<'a>(
            &'a self,
            _request: AgentRequest,
            mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>,
        > {
            Box::pin(async move {
                self.requests
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                on_event(AgentEvent::ToolCalls(vec![eggplant_agent::ToolCall {
                    id: "read-1".to_string(),
                    name: "read".to_string(),
                    arguments: r#"{"path":"main.rs"}"#.to_string(),
                }]));
                if self.fail {
                    on_event(AgentEvent::Failed(
                        "OpenAI response stopped for length".to_string(),
                    ));
                }
                on_event(AgentEvent::Complete);
                Ok(())
            })
        }
    }

    fn queued_call_model(
        fail: bool,
    ) -> (
        Model,
        Arc<std::sync::atomic::AtomicUsize>,
        tempfile::TempDir,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "hello").unwrap();
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model.agent.set_provider(Arc::new(QueuedCallProvider {
            fail,
            requests: requests.clone(),
        }));
        open_file(&mut model, &path);
        open(&mut model);
        model.agent.set_prompt("run tools");
        (model, requests, directory)
    }

    #[test]
    fn failed_round_never_executes_queued_tool_calls() {
        let (mut model, requests, _directory) = queued_call_model(true);
        let effect = submit(&mut model).unwrap();
        perform(&MessageManager::default(), &mut model, effect);

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Failed("OpenAI response stopped for length".to_string())
        );
        assert!(model.agent.session().tool_events().is_empty());
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn cancelled_run_never_contacts_provider_or_executes_tools() {
        let (mut model, requests, _directory) = queued_call_model(false);
        let effect = submit(&mut model).unwrap();
        interrupt(&mut model);
        perform(&MessageManager::default(), &mut model, effect);

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Cancelled
        );
        assert!(model.agent.session().tool_events().is_empty());
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    #[test]
    fn exhausted_output_budget_rejects_another_tool_round() {
        let progress = RunProgress {
            tool_output: MAX_TOOL_OUTPUT,
            ..RunProgress::default()
        };
        let round = ProviderRound {
            calls: vec![eggplant_agent::ToolCall {
                id: "read-1".to_string(),
                name: "read".to_string(),
                arguments: r#"{"path":"main.rs"}"#.to_string(),
            }],
            terminal: Some(RoundTerminal::Complete),
            ..ProviderRound::default()
        };
        let action = progress.prepare("read", round, Ok(()), false, &ToolRegistry::standard());

        assert!(matches!(
            action,
            RoundAction::Stop(Some(AgentEvent::Failed(message)))
                if message == "tool output limit reached"
        ));
    }

    #[test]
    fn repeated_tool_requests_continue_past_three_rounds() {
        #[derive(Debug)]
        struct RepeatingProvider {
            requests: Arc<std::sync::atomic::AtomicUsize>,
        }

        impl AgentProvider for RepeatingProvider {
            fn stream<'a>(
                &'a self,
                _request: AgentRequest,
                mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
            ) -> std::pin::Pin<
                Box<dyn Future<Output = Result<(), eggplant_agent::AgentError>> + Send + 'a>,
            > {
                Box::pin(async move {
                    let round = self
                        .requests
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                        + 1;
                    if round <= 3 {
                        on_event(AgentEvent::ToolCalls(vec![eggplant_agent::ToolCall {
                            id: "read-1".to_string(),
                            name: "read".to_string(),
                            arguments: r#"{"path":"main.rs"}"#.to_string(),
                        }]));
                    } else {
                        on_event(AgentEvent::TextDelta("done".to_string()));
                    }
                    on_event(AgentEvent::Complete);
                    Ok(())
                })
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("main.rs");
        std::fs::write(&path, "hello").unwrap();
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut model = initial_model(Some(directory.path().to_path_buf())).unwrap();
        model.agent.set_provider(Arc::new(RepeatingProvider {
            requests: requests.clone(),
        }));
        open_file(&mut model, &path);
        let manager = MessageManager::default();
        open(&mut model);
        model.agent.set_prompt("repeat read");
        let effect = submit(&mut model).unwrap();
        perform_to_completion(&manager, &mut model, effect);

        assert_eq!(
            model.agent.session().run().unwrap().status,
            RunStatus::Complete
        );
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 4);
        assert_eq!(model.agent.session().tool_events().len(), 3);
    }
}
