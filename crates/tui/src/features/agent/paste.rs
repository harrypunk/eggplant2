use crate::{
    capabilities::{
        clipboard::ClipboardReader,
        paste::{self, PasteCompletion, PasteRequest},
    },
    data_object::{Message, Model, StatusMessage},
    manager::effect::{Completion, Effect, FeatureCompletion, FeatureEffect},
};

pub fn paste(model: &mut Model) -> Option<Effect> {
    let clipboard = model.register.provider();
    paste_with_reader(model, clipboard)
}

pub fn paste_with_reader<C>(model: &mut Model, clipboard: C) -> Option<Effect>
where
    C: ClipboardReader + Send + 'static,
{
    let request = paste::paste_with_reader(model.agent.ui_mut(), clipboard)?;
    Some(Effect::feature(AgentPasteRequest(request)))
}

struct AgentPasteRequest<C>(PasteRequest<C, u64>);

impl<C> FeatureEffect for AgentPasteRequest<C>
where
    C: ClipboardReader + Send + 'static,
{
    fn perform(self: Box<Self>) -> Message {
        Message::FeatureCompletion(FeatureCompletion::new(AgentPasteCompletion(
            self.0.perform(),
        )))
    }
}

struct AgentPasteCompletion(PasteCompletion<u64>);

impl Completion for AgentPasteCompletion {
    fn update(self: Box<Self>, model: &mut Model) -> Option<Effect> {
        let outcome = self.0.apply(model.agent.ui_mut());
        match outcome {
            Some(Ok(())) => None,
            Some(Err(error)) => {
                let notification = crate::notifications::publish_status(
                    model,
                    StatusMessage::error(format!("Paste failed: {error}")),
                    Some("Agent"),
                );
                Some(notification)
            }
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::clipboard::ClipboardError;

    struct TestClipboard(Result<String, ClipboardError>);

    impl ClipboardReader for TestClipboard {
        fn read_text(&self) -> Result<String, ClipboardError> {
            self.0.clone()
        }
    }

    #[test]
    fn ctrl_v_uses_the_same_collapsed_paste_path_as_terminal_paste() {
        let directory = tempfile::tempdir().unwrap();
        let mut model =
            crate::startup::initial_model(Some(directory.path().to_path_buf())).unwrap();
        crate::agent::dialog::open(&mut model);
        let source = (1..=12)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let effect = paste_with_reader(&mut model, TestClipboard(Ok(source.clone()))).unwrap();
        let Effect::Feature(effect) = effect else {
            panic!("expected paste effect");
        };
        let message = effect.perform();
        crate::manager::message_manager::MessageManager::default().update(&mut model, message);

        assert_eq!(model.agent.prompt_state().value(), "[paste #1 +12 lines]");
        assert_eq!(model.agent.prompt(), source);
    }

    #[test]
    fn ctrl_v_key_publishes_the_agent_paste_action() {
        let directory = tempfile::tempdir().unwrap();
        let mut model =
            crate::startup::initial_model(Some(directory.path().to_path_buf())).unwrap();
        crate::agent::dialog::open(&mut model);
        let config = crate::config::Config::default();
        let keymap = crate::manager::keyboard_input_registry::Registry::from_config(
            &config.keymap,
            &crate::manager::command_registry::CommandRegistry::default(),
            &crate::composition::keymaps::catalog(),
        )
        .unwrap();
        let events = crate::manager::event_manager::EventManager::new(
            &config,
            keymap,
            crate::manager::text_input_registry::TextInputRegistry::builtin(),
        )
        .unwrap();

        let message = events
            .translate_event(
                crossterm::event::Event::Key(crossterm::event::KeyEvent::new(
                    crossterm::event::KeyCode::Char('v'),
                    crossterm::event::KeyModifiers::CONTROL,
                )),
                &model,
            )
            .unwrap();

        assert!(matches!(
            message,
            crate::manager::event_manager::TranslatedEvent::Input(input)
                if matches!(input.message, Message::GeneralAction(crate::data_object::GeneralAction::Paste))
        ));
    }

    #[test]
    fn stale_clipboard_completion_cannot_replace_a_newer_draft() {
        let directory = tempfile::tempdir().unwrap();
        let mut model =
            crate::startup::initial_model(Some(directory.path().to_path_buf())).unwrap();
        crate::agent::dialog::open(&mut model);
        let effect = paste_with_reader(&mut model, TestClipboard(Ok("old".to_string()))).unwrap();
        model.agent.set_prompt("new");

        let Effect::Feature(effect) = effect else {
            panic!("expected paste effect");
        };
        let message = effect.perform();
        crate::manager::message_manager::MessageManager::default().update(&mut model, message);

        assert_eq!(model.agent.prompt(), "new");
    }
}
