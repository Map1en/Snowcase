use std::cmp::Reverse;
use std::path::PathBuf;

use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::*;
use snowcase_core::BlobId;
use snowcase_core::unity::NotImported;
use snowcase_core::snapshot::Snapshot;

use crate::i18n::tr;
use crate::library_view::*;

pub(crate) struct Importing {
    package: (BlobId, String),
    pub(crate) result: Option<Result<(), NotImported>>,
}

impl LibraryView {
    fn import(&mut self, project: PathBuf, file: PathBuf, package: (BlobId, String), cx: &mut Context<Self>) {
        if let Some(importing) = &mut self.detail.importing {
            importing.result = None;
        }
        let sent = self.store.update(cx, |store, cx| store.import_into_unity(project, file, package.1.clone(), cx));
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            this.update(cx, |this, cx| {
                if let Some(importing) = this.detail.importing.as_mut().filter(|importing| importing.package == package) {
                    importing.result = Some(result);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn import_button(&self, ix: usize, package: (BlobId, String), cx: &Context<Self>) -> Button {
        let open = self.detail.importing.as_ref().is_some_and(|importing| importing.package == package);
        Button::new(("import", ix)).ghost().xsmall().label(tr!(cx, "unity.import")).selected(open).on_click(cx.listener(move |this, _, _, cx| {
            this.detail.importing = (!open).then(|| Importing { package: package.clone(), result: None });
            cx.notify();
        }))
    }

    pub(crate) fn render_import(&self, file: &str, package: &(BlobId, String), library: &Snapshot, cx: &Context<Self>) -> Option<Div> {
        let importing = self.detail.importing.as_ref().filter(|importing| importing.package == *package)?;
        let theme = cx.theme();
        let busy = self.store.read(cx).is_importing();
        let mut projects: Vec<_> = library.projects().filter(|project| !library.is_project_gone(project)).collect();
        projects.sort_by_key(|project| Reverse(library.project_scan(project.id).map(|scan| scan.stamp)));
        let choices = projects.into_iter().map(|project| {
            let (path, file, package) = (PathBuf::from(&project.path), PathBuf::from(file), package.clone());
            Button::new(("import-into", project.id.0 as usize))
                .outline()
                .xsmall()
                .label(project_name(&project.path))
                .tooltip(project.path.clone())
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.import(path.clone(), file.clone(), package.clone(), cx)))
        });
        let (note, color) = match &importing.result {
            None if busy => (tr!(cx, "unity.preparing"), theme.muted_foreground),
            None => (tr!(cx, "unity.choose"), theme.muted_foreground),
            Some(Ok(())) => (tr!(cx, "unity.sent"), theme.muted_foreground),
            Some(Err(NotImported::NoEditor(version))) => (tr!(cx, "unity.no_editor", version = version), theme.danger),
            Some(Err(NotImported::OtherEditor)) => (tr!(cx, "unity.other_editor"), theme.danger),
            Some(Err(NotImported::Starting)) => (tr!(cx, "unity.starting"), theme.danger),
            Some(Err(NotImported::Failed(error))) => (tr!(cx, "unity.failed", error = error), theme.danger),
        };
        Some(
            v_flex()
                .pl_4()
                .py_1()
                .gap_1()
                .text_xs()
                .child(div().id("import-note").test_support().text_color(color).child(note))
                .child(h_flex().id("import-projects").max_h(px(160.)).overflow_y_scroll().flex_wrap().gap_1().children(choices)),
        )
    }
}
