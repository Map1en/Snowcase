use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::{ItemChanges, ItemId};

use crate::i18n::tr;
use crate::library_view::*;
use crate::library_view::widgets::section;

pub(crate) const NOTE_PAUSE: Duration = Duration::from_millis(500);

pub(crate) struct NoteState {
    pub(in crate::library_view) input: Entity<TextareaState>,
    unsaved: HashMap<ItemId, (u64, String)>,
    edits: u64,
    closing: bool,
    pause: Option<Task<()>>,
}

impl NoteState {
    pub(in crate::library_view) fn new(window: &mut Window, cx: &mut Context<LibraryView>) -> Self {
        Self {
            input: cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6)),
            unsaved: HashMap::new(),
            edits: 0,
            closing: false,
            pause: None,
        }
    }

    pub(in crate::library_view) fn localize(&self, window: &mut Window, cx: &mut Context<LibraryView>) {
        let placeholder = tr!(cx, "note.placeholder");
        self.input.update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
    }

    pub(in crate::library_view) fn subscriptions(&self, window: &mut Window, cx: &mut Context<LibraryView>) -> Vec<Subscription> {
        vec![cx.subscribe_in(&self.input, window, |this, _, event, _, cx| this.note_typed(event, cx))]
    }

    pub(in crate::library_view) fn drop_unsaved(&mut self) {
        self.unsaved.clear();
    }
}

impl LibraryView {
    pub(crate) fn show_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.note.input.update(cx, |input, cx| input.marked_text_range(window, cx)).is_some() {
            return;
        }
        let library = self.store.read(cx).snapshot();
        let saved = self.selected.zip(library).and_then(|(id, library)| library.item(id)).map(|item| &item.note);
        let unsaved = self.selected.and_then(|id| self.note.unsaved.get(&id)).map(|(_, text)| text);
        let note = unsaved.or(saved).cloned().unwrap_or_default();
        if self.note.input.read(cx).value() != note {
            self.note.input.update(cx, |input, cx| input.set_value(note, window, cx));
        }
    }

    pub(crate) fn note_typed(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        match event {
            InputEvent::Change => {
                let text = self.note.input.read(cx).value().to_string();
                self.note.edits += 1;
                self.note.unsaved.insert(id, (self.note.edits, text));
                self.note.pause = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(NOTE_PAUSE).await;
                    this.update(cx, |this, cx| this.save_note(id, cx)).ok();
                }));
            }
            InputEvent::Blur => self.save_note(id, cx),
            _ => {}
        }
    }

    pub(crate) fn save_note(&mut self, id: ItemId, cx: &mut Context<Self>) {
        let Some((edit, text)) = self.note.unsaved.get(&id).cloned() else {
            return;
        };
        let changes = ItemChanges { note: Some(text), title: None };
        let saved = self.store.update(cx, |store, cx| store.change(cx, move |library| library.update_item(id, &changes)));
        cx.spawn(async move |this, cx| {
            if saved.await.is_some() {
                this.update(cx, |this, _| {
                    if this.note.unsaved.get(&id).is_some_and(|(latest, _)| *latest == edit) {
                        this.note.unsaved.remove(&id);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let unsaved: Vec<ItemId> = self.note.unsaved.keys().copied().collect();
        for id in unsaved {
            self.save_note(id, cx);
        }
        if !self.store.read(cx).is_busy() {
            return true;
        }
        if !std::mem::replace(&mut self.note.closing, true) {
            let written = self.store.update(cx, |store, cx| store.settled(cx));
            cx.spawn_in(window, async move |_, cx| {
                written.await;
                cx.update(|window, _| window.remove_window()).ok();
            })
            .detach();
        }
        false
    }

    pub(crate) fn render_note(&self, cx: &Context<Self>) -> Div {
        section(tr!(cx, "item.note"))
            .child(div().id("note").test_support().child(Textarea::new(&self.note.input).small()))
    }
}
