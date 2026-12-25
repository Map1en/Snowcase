use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use snowcase_core::snapshot::{Condition, LicenseCondition, Rule, Snapshot};
use snowcase_core::{ConditionId, ConditionKind};
use snowcase_core::library::Edit;

use crate::i18n::tr;
use crate::library_view::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Draft {
    id: Option<ConditionId>,
    rule: DraftRule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DraftRule {
    Words { kind: ConditionKind, search: String },
    License(Vec<LicenseCondition>),
}

fn kind_label(kind: ConditionKind, cx: &App) -> SharedString {
    match kind {
        ConditionKind::Wearer => tr!(cx, "condition.wearer"),
        ConditionKind::Part => tr!(cx, "condition.part"),
        ConditionKind::License => tr!(cx, "license.label"),
    }
}

fn terms_text(terms: &[LicenseCondition], cx: &App) -> String {
    terms
        .iter()
        .map(|term| {
            let answers: Vec<SharedString> = term.accepted.iter().map(|answer| answer_label(*answer, cx)).collect();
            format!("{}: {}", item_label(term.item, cx), answers.join(" / "))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) struct ConditionState {
    name: Entity<InputState>,
    words: Entity<InputState>,
    pub(super) editing: bool,
    draft: Option<Draft>,
    saving: bool,
}

impl ConditionState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<LibraryView>) -> Self {
        Self {
            name: cx.new(|cx| InputState::new(window, cx)),
            words: cx.new(|cx| InputState::new(window, cx)),
            editing: false,
            draft: None,
            saving: false,
        }
    }

    pub(super) fn localize(&self, window: &mut Window, cx: &mut Context<LibraryView>) {
        set_placeholder(&self.name, "condition.name", window, cx);
        set_placeholder(&self.words, "condition.words", window, cx);
    }

    pub(super) fn subscriptions(&self, window: &mut Window, cx: &mut Context<LibraryView>) -> Vec<Subscription> {
        [&self.name, &self.words]
            .map(|input| cx.subscribe_in(input, window, |this, _, event, window, cx| this.draft_typed(event, window, cx)))
            .into()
    }

    pub(super) fn refresh(&mut self, library: &Snapshot) {
        self.editing &= !library.conditions().is_empty();
    }

    pub(super) fn close(&mut self) {
        self.draft = None;
        self.editing = false;
    }
}

impl LibraryView {
    fn open_draft(&mut self, draft: Draft, name: &str, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.conditions.name.update(cx, |input, cx| input.set_value(name.to_owned(), window, cx));
        self.conditions.words.update(cx, |input, cx| input.set_value(words.to_owned(), window, cx));
        self.conditions.draft = Some(draft);
        cx.notify();
    }

    pub(crate) fn draft_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.filter.search.trim().to_owned();
        let draft = Draft { id: None, rule: DraftRule::Words { kind: ConditionKind::Part, search: search.clone() } };
        self.open_draft(draft, &search, &search, window, cx);
    }

    pub(crate) fn draft_license(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let terms = self.filter.license.clone();
        let name = terms_text(&terms, cx);
        self.open_draft(Draft { id: None, rule: DraftRule::License(terms) }, &name, "", window, cx);
    }

    fn draft_saved(&mut self, condition: &Condition, window: &mut Window, cx: &mut Context<Self>) {
        let (words, rule) = match &condition.rule {
            Rule::Words(words) => (words.join("，"), DraftRule::Words { kind: condition.kind, search: String::new() }),
            Rule::License(terms) => (String::new(), DraftRule::License(terms.clone())),
        };
        self.open_draft(Draft { id: Some(condition.id), rule }, &condition.name, &words, window, cx);
    }

    pub(crate) fn draft_typed(&mut self, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::PressEnter { .. } => self.save_draft(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        }
    }

    fn save_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.conditions.draft.clone().filter(|draft| !self.conditions.saving && self.draft_ready(draft, cx)) else {
            return;
        };
        self.conditions.saving = true;
        cx.notify();
        let name = self.conditions.name.read(cx).value().to_string();
        let words = self.conditions.words.read(cx).value().to_string();
        let (kind, rule) = match &draft.rule {
            DraftRule::Words { kind, .. } => (*kind, Rule::Words(words.split(TAG_SEPARATORS).map(str::to_owned).collect())),
            DraftRule::License(terms) => (ConditionKind::License, Rule::License(terms.clone())),
        };
        let saved = self
            .store
            .update(cx, |store, cx| store.change(cx, move |library| library.undoable(Edit::Condition, |library| library.save_condition(draft.id, kind, &name, rule))));
        cx.spawn_in(window, async move |this, cx| {
            let saved = saved.await.flatten();
            this.update_in(cx, |this, window, cx| {
                this.conditions.saving = false;
                cx.notify();
                let Some(id) = saved else {
                    return;
                };
                if this.conditions.draft.as_ref() == Some(&draft) {
                    this.conditions.draft = None;
                }
                if draft.id.is_none() {
                    this.conditions.editing = false;
                    this.filter.conditions.push(id);
                    match &draft.rule {
                        DraftRule::License(terms) if this.filter.license == *terms => this.filter.license.clear(),
                        DraftRule::Words { search, .. } if this.filter.search.trim() == search => {
                            this.top_bar.clear_search(window, cx);
                            this.filter.search.clear();
                        }
                        _ => {}
                    }
                }
                this.grid.fold_hits();
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    fn draft_ready(&self, draft: &Draft, cx: &App) -> bool {
        let words = self.conditions.words.read(cx).value();
        let worded = matches!(draft.rule, DraftRule::License(_)) || words.split(TAG_SEPARATORS).any(|word| !word.trim().is_empty());
        worded && !self.conditions.name.read(cx).value().trim().is_empty()
    }

    fn delete_draft(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.conditions.draft.take().and_then(|draft| draft.id) {
            self.filter.conditions.retain(|active| *active != id);
            self.edit(Edit::Condition, cx, move |library| library.delete_condition(id));
        }
        self.refresh(cx);
    }

    fn toggle_condition(&mut self, id: ConditionId, cx: &mut Context<Self>) {
        let active = &mut self.filter.conditions;
        match active.iter().position(|seen| *seen == id) {
            Some(ix) => {
                active.remove(ix);
            }
            None => active.push(id),
        }
        self.grid.fold_hits();
        self.refresh(cx);
    }

    pub(crate) fn render_conditions(&self, library: &Snapshot, cx: &Context<Self>) -> Option<Div> {
        if library.conditions().is_empty() && self.conditions.draft.is_none() {
            return None;
        }
        let theme = cx.theme();
        let groups = ConditionKind::ALL.iter().filter_map(|&kind| {
            let chips: Vec<Button> = library
                .conditions()
                .iter()
                .filter(|condition| condition.kind == kind)
                .map(|condition| self.render_condition(condition, cx))
                .collect();
            (!chips.is_empty()).then(|| {
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .items_center()
                    .child(div().text_xs().text_color(theme.muted_foreground).child(kind_label(kind, cx)))
                    .children(chips)
            })
        });
        let row = h_flex()
            .id("conditions")
            .test_support()
            .flex_wrap()
            .gap_x_4()
            .gap_y_1()
            .items_center()
            .px_4()
            .pb_2()
            .children(groups)
            .when(!self.filter.conditions.is_empty(), |this| {
                this.child(Button::new("conditions-clear").ghost().xsmall().label(tr!(cx, "condition.clear")).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.filter.conditions.clear();
                        this.refresh(cx);
                    }),
                ))
            })
            .when(!library.conditions().is_empty(), |this| {
                this.child(
                    Button::new("conditions-edit")
                        .ghost()
                        .xsmall()
                        .label(tr!(cx, if self.conditions.editing { "condition.done" } else { "condition.edit" }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.conditions.editing = !this.conditions.editing;
                            this.conditions.draft = None;
                            cx.notify();
                        })),
                )
            });
        Some(v_flex().child(row).children(self.conditions.draft.as_ref().map(|draft| self.render_draft(draft, cx))))
    }

    fn render_condition(&self, condition: &Condition, cx: &Context<Self>) -> Button {
        let id = condition.id;
        let editing = self.conditions.editing;
        let tip = match &condition.rule {
            Rule::Words(words) => words.join(" / "),
            Rule::License(terms) => terms_text(terms, cx),
        };
        let button = Button::new(("condition", id.0 as usize))
            .small()
            .compact()
            .label(if editing { format!("✎ {}", condition.name) } else { condition.name.clone() })
            .tooltip(tip);
        let button = if self.filter.conditions.contains(&id) && !editing { button.primary() } else { button.outline() };
        let condition = condition.clone();
        button.on_click(cx.listener(move |this, _, window, cx| {
            if this.conditions.editing {
                this.draft_saved(&condition, window, cx);
            } else {
                this.toggle_condition(id, cx);
            }
        }))
    }

    fn render_draft(&self, draft: &Draft, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let fields = match &draft.rule {
            DraftRule::License(terms) => div().text_xs().text_color(theme.muted_foreground).child(terms_text(terms, cx)).into_any_element(),
            DraftRule::Words { kind: chosen, .. } => {
                let kinds = [ConditionKind::Wearer, ConditionKind::Part];
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(div().w(px(340.)).child(Input::new(&self.conditions.words).id("condition-words").small()))
                    .child(
                        ButtonGroup::new("condition-kind")
                            .outline()
                            .small()
                            .children(kinds.map(|kind| {
                                Button::new(SharedString::from(format!("condition-kind-{}", kind.as_str())))
                                    .label(kind_label(kind, cx))
                                    .selected(*chosen == kind)
                            }))
                            .on_click(cx.listener(move |this, selected: &Vec<usize>, _, cx| {
                                let picked = selected.first().and_then(|ix| kinds.get(*ix));
                                if let (Some(Draft { rule: DraftRule::Words { kind, .. }, .. }), Some(picked)) = (&mut this.conditions.draft, picked) {
                                    *kind = *picked;
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }
        };
        h_flex()
            .id("condition-draft")
            .test_support()
            .flex_wrap()
            .gap_2()
            .items_center()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.primary.opacity(0.04))
            .child(div().w(px(160.)).child(Input::new(&self.conditions.name).id("condition-name").small()))
            .child(fields)
            .child(
                Button::new("condition-save")
                    .primary()
                    .small()
                    .label(tr!(cx, "condition.save"))
                    .loading(self.conditions.saving)
                    .disabled(self.conditions.saving || !self.draft_ready(draft, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.save_draft(window, cx))),
            )
            .when(draft.id.is_some(), |this| {
                this.child(
                    Button::new("condition-delete")
                        .ghost()
                        .small()
                        .label(tr!(cx, "action.remove"))
                        .on_click(cx.listener(|this, _, _, cx| this.delete_draft(cx))),
                )
            })
            .child(Button::new("condition-cancel").ghost().small().label(tr!(cx, "action.cancel")).on_click(cx.listener(
                |this, _, _, cx| {
                    this.conditions.draft = None;
                    cx.notify();
                },
            )))
    }
}
