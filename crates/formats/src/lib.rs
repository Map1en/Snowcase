mod archive;
mod digest;
mod kind;
mod package;
mod pdf;
mod picture;
mod rar;

pub use archive::{ArchiveEntry, ArchiveError, copy_zip_member, is_junk, list_7z, list_zip, list_zipped_unitypackage, read_zip_member, same_as_zip_members};
pub use digest::{QUICK_SPAN, crc32, quick_fingerprint};
pub use kind::{FileKind, HEADER_LEN, detect_kind, guess_kind};
pub use package::{PackageAsset, list_unitypackage};
pub use pdf::pdf_text;
pub use picture::{is_blank_preview, picture_mime, shrink_picture};
pub use rar::list_rar;
