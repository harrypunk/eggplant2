use eggplant_agent::{RetrySchedule, RunStatus};

use super::props::{AgentActivity, AgentViewProps};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RunStatusPresentation {
    Summary,
    Detailed,
}

/// Shared notice priority with presentation-specific run detail and idle text.
pub(super) fn status_text(
    props: &AgentViewProps<'_>,
    presentation: RunStatusPresentation,
    idle: &str,
) -> String {
    // Priority: model availability, storage warning, compaction, retry, run state, then idle.
    model_status(props)
        .or_else(|| storage_status(props))
        .or_else(|| compaction_status(props))
        .or_else(|| retry_status(props))
        .or_else(|| run_status(props, presentation))
        .unwrap_or_else(|| idle.to_string())
}

fn model_status(props: &AgentViewProps<'_>) -> Option<String> {
    props.model_notice.map(|notice| notice.text().to_string())
}

fn storage_status(props: &AgentViewProps<'_>) -> Option<String> {
    props
        .storage_error
        .map(|error| format!("Storage warning: {error}"))
}

fn compaction_status(props: &AgentViewProps<'_>) -> Option<String> {
    match props.footer.activity {
        AgentActivity::Compacting => Some("Compacting context".to_string()),
        AgentActivity::Ready => None,
    }
}

fn retry_status(props: &AgentViewProps<'_>) -> Option<String> {
    props.session.retry_schedule().map(format_retry_schedule)
}

fn run_status(props: &AgentViewProps<'_>, presentation: RunStatusPresentation) -> Option<String> {
    props
        .session
        .run()
        .map(|run| match (&run.status, presentation) {
            (RunStatus::Failed(error), RunStatusPresentation::Detailed) => {
                format!("Failed: {error}")
            }
            (status, _) => status.label().to_string(),
        })
}

fn format_retry_schedule(schedule: RetrySchedule) -> String {
    let delay = if schedule.delay.is_zero() {
        "now".to_string()
    } else if schedule.delay.as_millis() < 1_000 {
        format!("{}ms", schedule.delay.as_millis())
    } else {
        format!("{:.1}s", schedule.delay.as_secs_f64())
    };
    format!(
        "Retrying {}/{} in {delay}",
        schedule.attempt, schedule.max_retries
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{
        component::{
            agent::{AgentFooterProps, AgentPromptProps, SurfaceNavigation},
            text_input::TextInput,
        },
        theme::Theme,
    };
    use eggplant_agent::AgentSession;

    #[test]
    fn retry_schedule_is_visible_before_run_status() {
        let mut session = AgentSession::default();
        let run = session.begin("question".to_string()).unwrap();
        session.schedule_retry(
            run,
            RetrySchedule {
                attempt: 1,
                max_retries: 3,
                delay: Duration::from_secs(2),
            },
        );
        let prompt = TextInput::new("");
        let theme = Theme::default();
        let props = AgentViewProps {
            session: &session,
            prompt: AgentPromptProps::new(&prompt),
            navigation: SurfaceNavigation::default(),
            storage_error: None,
            model_notice: None,
            footer: AgentFooterProps::default(),
            styles: theme.ui(),
        };

        assert_eq!(
            status_text(&props, RunStatusPresentation::Summary, "Ready"),
            "Retrying 1/3 in 2.0s"
        );
    }

    #[test]
    fn compacting_activity_is_visible_before_idle_status() {
        let session = AgentSession::default();
        let prompt = TextInput::new("");
        let theme = Theme::default();
        let props = AgentViewProps {
            session: &session,
            prompt: AgentPromptProps::new(&prompt),
            navigation: SurfaceNavigation::default(),
            storage_error: None,
            model_notice: None,
            footer: AgentFooterProps::default().with_activity(AgentActivity::Compacting),
            styles: theme.ui(),
        };

        assert_eq!(
            status_text(&props, RunStatusPresentation::Summary, "Ready"),
            "Compacting context"
        );
    }
}
