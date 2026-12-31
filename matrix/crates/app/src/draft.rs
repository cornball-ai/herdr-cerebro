//! One unsent conversation per workspace tab. Only the first send starts an agent.
mod routes;

use crate::{ChatPlacement, SpaceTarget, session_picker::RevealChatTab};
use gpui_kit::component::{
    ActiveTheme, Disableable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use routes::Agent;

pub(crate) fn bot_ids(helper: &std::path::Path) -> Vec<String> {
    routes::catalog(helper, false)
        .0
        .into_iter()
        .map(|a| a.id)
        .filter(|id| id.starts_with('@'))
        .collect()
}
pub(crate) fn image_agent(helper: &std::path::Path, owner: &str) -> Option<String> {
    routes::image_agent(helper, owner)
}
use std::path::PathBuf;

#[derive(Clone, Copy)]
enum Field {
    Agent,
    Runtime,
    Machine,
    Model,
    Folder,
}

pub(crate) struct Draft {
    id: String,
    rooms: AnyView,
    helper: PathBuf,
    reveal: RevealChatTab,
    input: Entity<TextareaState>,
    dir: Entity<InputState>,
    context: Entity<InputState>,
    include_context: bool,
    _changed: Subscription,
    account_changes: Option<Subscription>,
    agents: Vec<Agent>,
    machines: Vec<String>,
    account: (String, u128),
    preview: bool,
    changed_agent: bool,
    agent: usize,
    runtime: usize,
    machine: usize,
    model: usize,
    folder: usize,
    options_generation: u64,
    busy: bool,
    error: Option<String>,
    pending: Option<String>,
}

impl Draft {
    pub fn new(
        id: String,
        rooms: AnyView,
        helper: PathBuf,
        mut machines: Vec<String>,
        reveal: RevealChatTab,
        w: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        machines.retain(|m| crate::ui::native::valid_alias(m));
        machines.sort();
        machines.dedup();
        machines.insert(0, String::new());
        cx.new(|cx| {
            let input = cx.new(|cx| {
                TextareaState::new(w, cx)
                    .placeholder("Message")
                    .auto_grow(1, 8)
                    .submit_on_enter(true)
            });
            let changed = cx.subscribe_in(
                &input,
                w,
                |this: &mut Self, _, event: &InputEvent, w, cx| {
                    if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                        this.submit(w, cx);
                    }
                    cx.notify();
                },
            );
            let focus = input.read(cx).focus_handle(cx);
            w.defer(cx, move |w, cx| focus.focus(w, cx));
            let mut draft = Self {
                id,
                rooms,
                helper,
                reveal,
                input,
                dir: cx
                    .new(|cx| InputState::new(w, cx).placeholder("Working directory (optional)")),
                context: cx.new(|cx| {
                    InputState::new(w, cx).placeholder("Include context with the first message")
                }),
                _changed: changed,
                account_changes: None,
                include_context: false,
                agents: Vec::new(),
                machines,
                account: Default::default(),
                preview: false,
                changed_agent: false,
                agent: 0,
                runtime: 0,
                machine: 0,
                model: 0,
                folder: 0,
                options_generation: 0,
                busy: false,
                error: None,
                pending: None,
            };
            draft.refresh(cx);
            draft
        })
    }
    // Only seed a newly-created draft. No title, room content or history
    // goes to the image agent. Sending requires a separate user action.
    pub fn prepare_avatar(&mut self, bot: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.agents.iter().position(|a| a.id == bot) else {
            self.error = Some("The image agent is unavailable for this account.".into());
            cx.notify();
            return;
        };
        self.choose(Field::Agent, index, cx);
        self.input.update(cx, |i, cx| {
            i.set_value("/image Create a square chat avatar featuring ", w, cx)
        });
        cx.notify();
    }
    pub fn focus(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
    pub fn update_hosts(&mut self, hosts: &[String], cx: &mut Context<Self>) {
        // A host may connect after the window opened. Keep a selected host even
        // through a disconnect so a prompt cannot silently move to localhost.
        let mut next = hosts.to_vec();
        if let Some(selected) = self.machine() {
            next.push(selected);
        }
        next.retain(|m| crate::ui::native::valid_alias(m));
        next.sort();
        next.dedup();
        next.insert(0, String::new());
        if self.machines != next {
            self.machine = next
                .iter()
                .position(|h| *h == self.machines[self.machine])
                .unwrap_or_default();
            self.machines = next;
            cx.notify();
        }
    }
    pub fn launch_failed(&mut self, why: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(why);
        cx.notify();
    }
    fn account(&self, cx: &App) -> (String, u128) {
        crate::matrix_entity(&self.rooms, cx)
            .map(|entity| {
                let snapshot = &entity.read(cx).snapshot;
                (snapshot.user_id.clone(), snapshot.account_instance)
            })
            .unwrap_or_default()
    }
    fn machine(&self) -> Option<String> {
        (self.machine > 0).then(|| self.machines[self.machine].clone())
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.account = self.account(cx);
        self.preview = crate::matrix_entity(&self.rooms, cx).is_some_and(|e| e.read(cx).preview);
        self.options_generation += 1;
        let generation = self.options_generation;
        let previous = self
            .agents
            .get(self.agent)
            .filter(|_| self.changed_agent)
            .map(|a| a.id.clone());
        let (mut agents, default) = routes::catalog(&self.helper, self.preview);
        let owner = self.account.0.clone();
        let server = owner.split_once(':').map(|(_, s)| s);
        agents.retain(|a| {
            !a.id.starts_with('@')
                || (server.is_some() && a.id.split_once(':').map(|(_, s)| s) == server)
        });
        let selected = previous.as_deref().unwrap_or(&default);
        self.agent = agents
            .iter()
            .position(|a| a.id == selected)
            .unwrap_or_else(|| agents.iter().position(|a| a.id == "codex").unwrap());
        self.agents = agents;
        self.reset_choices();
        if self.preview {
            return;
        }
        let machine = self.machine();
        let helper = self.helper.clone();
        cx.spawn(async move |this, cx| {
            let (codex, bots) = cx
                .background_spawn(async move {
                    (
                        routes::codex_options(&helper, machine.as_deref()),
                        routes::bridge(&owner, machine.as_deref()),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.options_generation != generation || this.busy || this.pending.is_some() {
                    return;
                }
                if let Some(a) = this.agents.iter_mut().find(|a| a.id == "codex") {
                    a.choices = codex;
                }
                for agent in bots {
                    if !this.agents.iter().any(|a| a.id == agent.id) {
                        this.agents.push(agent);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn reset_choices(&mut self) {
        self.runtime = 0;
        self.model = 0;
        self.folder = 0;
        self.error = None;
    }
    fn choose(&mut self, field: Field, n: usize, cx: &mut Context<Self>) {
        if self.busy || self.pending.is_some() {
            return;
        }
        match field {
            Field::Agent => {
                self.agent = n;
                self.changed_agent = true;
                self.reset_choices();
            }
            Field::Machine => {
                self.machine = n;
                self.refresh(cx);
            }
            Field::Runtime => {
                self.runtime = n;
                self.folder = 0;
            }
            Field::Model => self.model = n,
            Field::Folder => self.folder = n,
        }
        cx.notify();
    }
    fn selector(
        &self,
        id: &'static str,
        field: Field,
        labels: Vec<String>,
        index: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let target = cx.weak_entity();
        let selectable = labels.len() > 1 && !self.busy && self.pending.is_none();
        let label = labels[index].clone();
        if !selectable {
            return div()
                .px_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label)
                .into_any_element();
        }
        Button::new(id)
            .ghost()
            .label(format!("{label}  ▾"))
            .tab_stop(true)
            .dropdown_menu(move |mut menu, _, _| {
                for (n, name) in labels.iter().enumerate() {
                    let weak = target.clone();
                    menu = menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(n == index)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |d, cx| d.choose(field, n, cx));
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }
    fn ready(&mut self, key: String, title: String, w: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        let target = SpaceTarget::Chat {
            key,
            title,
            linked_room: None,
            placement: ChatPlacement::Draft(self.id.clone()),
        };
        let reveal = self.reveal.clone();
        w.defer(cx, move |w, cx| reveal(target, w, cx));
    }
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let text = self.input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let title = routes::title(&text);
        let extra = if self.include_context {
            self.context.read(cx).value().trim().to_owned()
        } else {
            String::new()
        };
        let text = if extra.is_empty() {
            text
        } else {
            format!("{extra}\n\n{text}")
        };
        let agent = self.agents[self.agent].clone();
        let bot = agent.id;
        let machine = self.machine();
        self.error = None;
        cx.notify();
        if bot == "claude" || bot == "corteza" {
            self.busy = true;
            let target = SpaceTarget::Launch {
                draft: self.id.clone(),
                program: bot,
                machine: machine.unwrap_or_default(),
                folder: self.dir.read(cx).value().trim().to_owned(),
                message: text,
            };
            let show = self.reveal.clone();
            w.defer(cx, move |w, cx| show(target, w, cx));
            return;
        }
        if bot == "codex" {
            let helper = self.helper.clone();
            let model = self
                .model
                .checked_sub(1)
                .map(|i| agent.choices.models[i].0.clone());
            let folder = (self.runtime > 0).then(|| agent.choices.folders[self.folder].0.clone());
            let request = self.id.trim_start_matches("draft/").to_owned();
            self.busy = true;
            cx.spawn_in(w, async move |this, cx| {
                let result = cx
                    .background_spawn(async move {
                        routes::start_codex(helper, machine, &request, &text, model, folder)
                    })
                    .await;
                let _ = this.update_in(cx, |this, w, cx| {
                    match result {
                        Ok(s) => this.ready(
                            format!("native/{}/{}", s.machine.unwrap_or_default(), s.id),
                            s.title,
                            w,
                            cx,
                        ),
                        Err(e) => {
                            this.busy = false;
                            this.error = Some(e);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        let Some(entity) = crate::matrix_entity(&self.rooms, cx) else {
            return;
        };
        let (owner, instance) = self.account.clone();
        let title = if self.preview || routes::share_title(&self.helper, &owner) {
            title
        } else {
            format!("Chat with {}", agent.label.trim_end_matches(" · Matrix"))
        };
        if owner.is_empty() || self.account(cx) != self.account {
            self.error = Some("The Matrix account changed. Start a new conversation.".into());
            return;
        }
        if self.preview {
            let id = format!("offline-topic-{}", self.id.trim_start_matches("draft/"));
            entity.update(cx, |app, cx| {
                let now = jiff::Timestamp::now().as_millisecond();
                app.fresh.preview_messages.insert(id.clone(), (text, now));
                app.snapshot.rooms.insert(
                    0,
                    crate::backend::Room {
                        id: id.clone(),
                        name: title.clone(),
                        encrypted: true,
                        recency: now as u64,
                        latest_timestamp_ms: Some(now as u64),
                        ..Default::default()
                    },
                );
                cx.notify();
            });
            self.ready(format!("matrix/{owner}/{id}"), title, w, cx);
            return;
        }
        let Some(backend) = entity.read(cx).backend.clone() else {
            self.error = Some("Connect to Matrix to start this chat.".into());
            return;
        };
        let (prompt, model) =
            routes::opening(&agent.choices, self.runtime, self.folder, self.model, &text);
        let mut pending = self.pending.clone();
        let name = title.clone();
        self.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let (pending, result) = cx
                .background_spawn(async move {
                    let result = (|| {
                        if pending.is_none() {
                            pending = Some(
                                backend
                                    .open_agent_topic(instance, &bot, &name)
                                    .map_err(|e| e.to_string())?,
                            );
                        }
                        let room = pending.as_deref().unwrap();
                        backend
                            .post_agent_draft(instance, room, &bot, &prompt, model.as_deref())
                            .map_err(|e| e.to_string())?;
                        Ok::<_, String>(room.to_owned())
                    })();
                    (pending, result)
                })
                .await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.pending = pending;
                this.busy = false;
                match result {
                    Ok(room) => this.ready(format!("matrix/{owner}/{room}"), title, w, cx),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Draft {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.account_changes.is_none()
            && let Some(entity) = crate::matrix_entity(&self.rooms, cx)
        {
            self.account_changes = Some(cx.observe(&entity, |this, _, cx| {
                if this.account(cx) != this.account {
                    cx.notify();
                }
            }));
        }
        if !self.busy && self.pending.is_none() && self.account(cx) != self.account {
            // A restored login should offer the user's bots. Don't silently
            // retarget a question that was already being written to Codex.
            if !self.input.read(cx).value().is_empty() || !self.context.read(cx).value().is_empty()
            {
                self.changed_agent = true;
            }
            if self.account.0.is_empty() || self.input.read(cx).value().is_empty() {
                self.refresh(cx);
            }
        }
        let agent = &self.agents[self.agent];
        let opts = &agent.choices;
        let terminal = matches!(agent.id.as_str(), "claude" | "corteza");
        let codex = agent.id == "codex";
        let locked = self.busy || self.pending.is_some();
        let mut controls = h_flex().flex_wrap().gap_1().child(self.selector(
            "agent",
            Field::Agent,
            self.agents.iter().map(|a| a.label.clone()).collect(),
            self.agent,
            cx,
        ));
        let runtimes = if opts.runtimes.is_empty() {
            vec![if agent.id.starts_with('@') {
                "Matrix".to_owned()
            } else {
                "Native".to_owned()
            }]
        } else {
            opts.runtimes
                .iter()
                .map(|s| match s.as_str() {
                    "host" | "native" => "Native".to_owned(),
                    "container" => "Container".to_owned(),
                    _ => s.clone(),
                })
                .collect()
        };
        controls =
            controls.child(self.selector("runtime", Field::Runtime, runtimes, self.runtime, cx));
        if !agent.id.starts_with('@') || !opts.runtimes.is_empty() {
            let mut hosts = self.machines.clone();
            hosts[0] = "This computer".into();
            controls =
                controls.child(self.selector("machine", Field::Machine, hosts, self.machine, cx));
        }
        if !opts.models.is_empty() {
            let labels =
                std::iter::once(opts.default_model.clone().unwrap_or("Default model".into()))
                    .chain(opts.models.iter().map(|m| m.1.clone()))
                    .collect();
            controls = controls.child(self.selector("model", Field::Model, labels, self.model, cx));
        }
        if !opts.folders.is_empty() && (!codex || self.runtime > 0) {
            controls = controls.child(self.selector(
                "workspace",
                Field::Folder,
                opts.folders.iter().map(|d| d.1.clone()).collect(),
                self.folder,
                cx,
            ));
        }
        let action = if self.busy {
            "Starting…"
        } else if self.pending.is_some() {
            "Retry"
        } else if terminal {
            "Open terminal"
        } else {
            "Send"
        };
        v_flex()
            .size_full()
            .justify_end()
            .p_2()
            .gap_2()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .when_some(self.error.clone(), |v, e| {
                v.child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().child(e.clone()))
                        .child(crate::ui::copy_button("new-error", "Copy error", e.into())),
                )
            })
            .when(agent.id == "corteza", |v| {
                v.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("Corteza opens in Terminal with this text as initial context."),
                )
            })
            .child(
                h_flex()
                    .items_end()
                    .gap_2()
                    .child(
                        div().key_context("Composer").flex_1().min_w_0().child(
                            Textarea::new(&self.input)
                                .text_size(rems(1.))
                                .disabled(locked),
                        ),
                    )
                    .child(
                        Button::new("start")
                            .primary()
                            .label(action)
                            .tab_stop(false)
                            .disabled(self.busy || self.input.read(cx).value().trim().is_empty())
                            .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))),
                    ),
            )
            .child(
                controls.child(
                    Button::new("toggle-context")
                        .ghost()
                        .label(if self.include_context {
                            "Remove context"
                        } else {
                            "+ Context"
                        })
                        .disabled(locked)
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.include_context = !this.include_context;
                            if this.include_context {
                                this.context.read(cx).focus_handle(cx).focus(w, cx);
                            }
                            cx.notify();
                        })),
                ),
            )
            .when(terminal, |v| {
                v.child(Input::new(&self.dir).disabled(locked))
            })
            .when(self.include_context, |v| {
                v.child(Input::new(&self.context).disabled(locked))
            })
    }
}
