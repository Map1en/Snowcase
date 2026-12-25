pub mod disk;
mod ingest;
pub mod library;
pub mod lookup;
pub mod purchases;
pub mod snapshot;
mod web;

pub use ingest::files::FileInfo;
pub use ingest::names::{CodePage, tag_key};
pub use ingest::vn3::{Vn3Answer, Vn3Item, parse_vn3};
pub use snowcase_formats::FileKind;
pub use snowcase_store::{
    Backup, BlobId, BlobLocation, ConditionId, ConditionKind, FacetKey, FacetNode, FacetOrigin, FacetValue, FolderId, ImageOrigin, Item, ItemChanges, ItemId,
    LocationState, Project, ProjectId, RootId, StoreError, TagId, list_backups,
};
pub use web::Web;

pub mod unity {
    pub use crate::ingest::project::{
        Editors, NotImported, ReadError, editor_version, find_projects, forget_unpacked_packages, import_arguments, is_open, read_project, unpack_package,
    };
}
