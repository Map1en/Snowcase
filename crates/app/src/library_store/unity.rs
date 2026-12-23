use std::path::PathBuf;

use gpui_kit::*;
use snowcase_core::ingest::project::{NotImported, unpack_package};

use super::LibraryStore;

impl LibraryStore {
    #[cfg(test)]
    pub fn set_unity(&mut self, unity: Option<crate::utils::unity::Import>) {
        self.unity = unity;
    }

    pub fn can_import(&self) -> bool {
        self.unity.is_some() && self.snapshot().is_some_and(|library| library.projects().any(|project| !library.is_project_gone(project)))
    }

    pub fn is_importing(&self) -> bool {
        self.importing
    }

    pub fn import_into_unity(&mut self, project: PathBuf, file: PathBuf, member: String, cx: &mut Context<Self>) -> Task<Result<(), NotImported>> {
        let Some(import) = self.unity.clone().filter(|_| !self.importing) else {
            return Task::ready(Err(NotImported::Starting));
        };
        self.importing = true;
        cx.notify();
        let sent = cx.background_spawn(async move {
            let package = match member.is_empty() {
                true => file,
                false => unpack_package(&file, &member).map_err(|error| NotImported::Failed(error.to_string()))?,
            };
            import(&project, &package)
        });
        cx.spawn(async move |this, cx| {
            let result = sent.await;
            this.update(cx, |this, cx| {
                this.importing = false;
                cx.notify();
            })
            .ok();
            result
        })
    }
}
