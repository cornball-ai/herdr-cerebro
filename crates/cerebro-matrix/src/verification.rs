// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Self-verification for one saved Matrix device. Each button belongs to
//! one displayed step. Never apply an old click to the newest SDK request.
use crate::Result;
use matrix_sdk::{
    Client,
    encryption::{
        VerificationState,
        verification::{SasState, Verification, VerificationRequestState},
    },
    ruma::events::key::verification::VerificationMethod,
};
use serde_json::{Value, json};
use twayblade_core::security::Security;
use uuid::Uuid;

const CHANGED: &str = "The verification changed. Check the other device and try again.";
const FAILED: &str = "Verification failed. Start a new request on the other device.";

pub struct Incoming {
    security: Security,
    displayed: Option<Step>,
}

pub(crate) fn trusted(client: &Client) -> Option<bool> {
    match client.encryption().verification_state().get() {
        VerificationState::Verified => Some(true),
        VerificationState::Unverified => Some(false),
        VerificationState::Unknown => None,
    }
}

struct Step {
    token: Uuid,
    flow: String,
    view: Value,
}

impl Step {
    fn show(previous: Option<Self>, flow: &str, view: Value) -> Self {
        if let Some(old) = previous
            && old.flow == flow
            && old.view == view
        {
            return old;
        }
        Self {
            token: Uuid::new_v4(),
            flow: flow.into(),
            view,
        }
    }

    fn check(&self, body: &Value) -> Result<()> {
        if body["token"] != self.token.to_string() {
            return Err(CHANGED);
        }
        match (self.view["phase"].as_str(), body["choice"].as_str()) {
            (Some("request"), Some("accept" | "cancel"))
            | (Some("waiting" | "confirmed" | "unsupported"), Some("cancel"))
            | (Some("compare"), Some("match" | "mismatch" | "cancel")) => Ok(()),
            _ => Err(CHANGED),
        }
    }
}

impl Incoming {
    pub fn new(client: &Client) -> Self {
        Self {
            security: Security::listen(client.clone()),
            displayed: None,
        }
    }

    fn update(&mut self) -> Option<&Step> {
        let previous = self.displayed.take();
        let request = self.security.self_request()?;
        let mut view = match request.state() {
            VerificationRequestState::Created { .. } if request.we_started() => {
                json!({"phase":"waiting"})
            }
            VerificationRequestState::Requested {
                other_device_data,
                their_methods,
            } => {
                let phase = if their_methods.contains(&VerificationMethod::SasV1) {
                    "request"
                } else {
                    "unsupported"
                };
                json!({"phase":phase,"device":other_device_data.device_id()})
            }
            VerificationRequestState::Ready {
                other_device_data, ..
            } => {
                json!({"phase":"waiting","device":other_device_data.device_id()})
            }
            VerificationRequestState::Transitioned {
                verification: Verification::SasV1(sas),
            } => {
                let device = sas.other_device().device_id();
                match sas.state() {
                    SasState::KeysExchanged { .. } => {
                        if let Some(emoji) = sas.emoji() {
                            let emoji = emoji.map(|e| [e.symbol, e.description]);
                            json!({"phase":"compare","device":device,"emoji":emoji})
                        } else {
                            json!({"phase":"unsupported","device":device})
                        }
                    }
                    SasState::Confirmed => json!({"phase":"confirmed","device":device}),
                    SasState::Done { .. } => json!({"phase":"done"}),
                    SasState::Cancelled(_) => json!({"phase":"cancelled"}),
                    _ => json!({"phase":"waiting","device":device}),
                }
            }
            VerificationRequestState::Done => json!({"phase":"done"}),
            VerificationRequestState::Cancelled(_) => json!({"phase":"cancelled"}),
            _ => return None,
        };
        view["user"] = json!(request.other_user_id());
        Some(
            self.displayed
                .insert(Step::show(previous, request.flow_id(), view)),
        )
    }

    pub fn pending(&mut self) -> Option<Uuid> {
        self.notification().map(|(token, _)| token)
    }

    // Only an incoming request needs a dialog. Never pass emoji or names to the sidebar.
    pub(crate) fn notification(&mut self) -> Option<(Uuid, bool)> {
        let step = self.update()?;
        matches!(
            step.view["phase"].as_str(),
            Some("request" | "waiting" | "compare" | "confirmed" | "unsupported")
        )
        .then_some((step.token, step.view["phase"] == "request"))
    }

    pub fn status(&mut self, client: &Client) -> Value {
        let mut result = json!({
            "localDevice":client.device_id(),
            "user":client.user_id(),
            "trusted":trusted(client)
        });
        if let Some(step) = self.update() {
            result["verification"] = step.view.clone();
            result["verification"]["token"] = json!(step.token);
        }
        result
    }

    pub async fn respond(&mut self, body: &Value) -> Result<()> {
        let request = self.security.self_request().ok_or(CHANGED)?;
        let step = self.update().ok_or(CHANGED)?;
        if step.flow != request.flow_id() {
            return Err(CHANGED);
        }
        step.check(body)?;
        let choice = body["choice"].as_str().ok_or(CHANGED)?;
        match (choice, request.state()) {
            ("accept", VerificationRequestState::Requested { .. }) => {
                request
                    .accept_with_methods(vec![VerificationMethod::SasV1])
                    .await
            }
            (
                "match" | "mismatch",
                VerificationRequestState::Transitioned {
                    verification: Verification::SasV1(sas),
                },
            ) if matches!(sas.state(), SasState::KeysExchanged { .. }) => {
                if choice == "match" {
                    sas.confirm().await
                } else {
                    sas.mismatch().await
                }
            }
            (
                "cancel",
                VerificationRequestState::Transitioned {
                    verification: Verification::SasV1(sas),
                },
            ) => sas.cancel().await,
            ("cancel", _) => request.cancel().await,
            _ => return Err(CHANGED),
        }
        .map_err(|_| FAILED)
    }

    pub async fn start(&mut self, client: &Client, body: &Value) -> Result<()> {
        if self.pending().is_some()
            || body["user"] != json!(client.user_id())
            || body["localDevice"] != json!(client.device_id())
            || client.user_id().is_none()
            || client.device_id().is_none()
        {
            return Err(CHANGED);
        }
        self.security.request_self_verification().await.map_err(|e|match e {
            twayblade_core::security::SecurityError::NoSignedSession =>
                "No verified device found. Restore this account in a trusted Matrix client first.",
            _=> "Could not start verification. Check the account and try again."
        })
    }
}

#[cfg(test)]
mod integration;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_belongs_to_one_request_and_one_comparison() {
        let view = json!({"phase":"compare","device":"PHONE","emoji":["example"]});
        let step = Step::show(None, "a", view.clone());
        let click = json!({"token":step.token,"choice":"match"});
        let same = Step::show(Some(step), "a", view.clone());
        assert!(same.check(&click).is_ok());
        assert!(
            same.check(&json!({"token":same.token,"choice":"mismatch"}))
                .is_ok()
        );
        let changed = Step::show(Some(same), "b", view.clone());
        assert_eq!(changed.check(&click), Err(CHANGED));
        let second = json!({"token":changed.token,"choice":"match"});
        let other = Step::show(
            Some(changed),
            "b",
            json!({"phase":"compare","emoji":["other"]}),
        );
        assert_eq!(other.check(&second), Err(CHANGED));
    }

    #[test]
    fn accepting_a_request_cannot_confirm_a_device() {
        for phase in [
            "request",
            "waiting",
            "confirmed",
            "unsupported",
            "cancelled",
            "done",
        ] {
            let step = Step::show(None, "a", json!({"phase":phase}));
            assert_eq!(
                step.check(&json!({"token":step.token,"choice":"cancel"}))
                    .is_ok(),
                !matches!(phase, "cancelled" | "done")
            );
            assert_eq!(
                step.check(&json!({"token":step.token,"choice":"match"})),
                Err(CHANGED)
            );
            assert_eq!(
                step.check(&json!({"token":step.token,"choice":"accept"}))
                    .is_ok(),
                phase == "request"
            );
        }
    }
}
