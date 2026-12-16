use crate::{
    scheduling::is_quiet_at, Config, DataEpisode, DecisionOutcome, DecisionState, Evaluation,
    Notification, Recommendation,
};
use chrono::{DateTime, Utc};

pub struct TickPlan {
    pub state: DecisionState,
    pub notifications: Vec<PendingNotification>,
}
pub enum PendingNotification {
    DataProblem(Notification),
    Recommendation {
        recommendation: Recommendation,
        notification: Notification,
    },
}
impl PendingNotification {
    pub fn notification(&self) -> &Notification {
        match self {
            Self::DataProblem(notification) | Self::Recommendation { notification, .. } => {
                notification
            }
        }
    }
    pub fn acknowledge(&self, state: &mut DecisionState) {
        match self {
            Self::DataProblem(_) => {
                if let Some(episode) = &mut state.data_episode {
                    episode.notification_sent = true;
                }
            }
            Self::Recommendation { recommendation, .. } => {
                state.last_successfully_published = Some(*recommendation)
            }
        }
    }
}

pub fn plan_tick(
    config: &Config,
    previous: &DecisionState,
    evaluation: Evaluation,
    evaluated_at: DateTime<Utc>,
) -> TickPlan {
    let mut state = evaluation.next_state;
    state.data_episode = if evaluation.unavailable_fields.is_empty() {
        None
    } else {
        Some(DataEpisode {
            started_at: previous
                .data_episode
                .as_ref()
                .map_or(evaluated_at, |episode| episode.started_at),
            unavailable_fields: evaluation.unavailable_fields,
            notification_sent: previous
                .data_episode
                .as_ref()
                .is_some_and(|episode| episode.notification_sent),
        })
    };
    let mut notifications = Vec::new();
    if !is_quiet_at(
        evaluated_at,
        config.timezone,
        config.quiet_start_hour,
        config.quiet_end_hour,
    ) {
        if let Some(episode) = state
            .data_episode
            .as_ref()
            .filter(|episode| !episode.notification_sent)
        {
            notifications.push(PendingNotification::DataProblem(Notification {
                title: "Weather data problem".to_owned(),
                message: format!("Required weather or air-quality inputs are unavailable: {}. No window position was measured.", episode.unavailable_fields.join(", ")),
                location: config.location_name.clone(), evaluated_at, recommendation: None,
            }));
        }
        let candidate = match evaluation.outcome {
            DecisionOutcome::Hold => None,
            DecisionOutcome::Close { reasons } => Some((
                Recommendation::Close,
                format!(
                    "Recommendation: close the windows.\nActive reasons:\n- {}",
                    reasons.join("\n- ")
                ),
            )),
            DecisionOutcome::Open { values } => Some((
                Recommendation::Open,
                format!(
                    "Recommendation: open the windows.\nSupporting values:\n- {}",
                    values.join("\n- ")
                ),
            )),
        };
        if let Some((recommendation, message)) = candidate.filter(|(recommendation, _)| {
            state.last_successfully_published != Some(*recommendation)
        }) {
            notifications.push(PendingNotification::Recommendation {
                recommendation,
                notification: Notification {
                    title: match recommendation {
                        Recommendation::Open => "🟢🪟 OPEN",
                        Recommendation::Close => "🔴🪟 CLOSE",
                    }
                    .to_owned(),
                    message,
                    location: config.location_name.clone(),
                    evaluated_at,
                    recommendation: Some(recommendation),
                },
            });
        }
    }
    TickPlan {
        state,
        notifications,
    }
}
