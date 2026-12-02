use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread;

const PARSER_STACK: usize = 64 << 20;

pub fn pdf_text(bytes: &[u8]) -> Result<String, String> {
    thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(PARSER_STACK)
            .spawn_scoped(scope, || catch_unwind(AssertUnwindSafe(|| pdf_extract::extract_text_from_mem(bytes))))
            .map_err(|error| error.to_string())?
            .join()
            .unwrap_or_else(Err)
            .map_err(|_| "the PDF could not be read".to_string())?
            .map_err(|error| error.to_string())
    })
}

#[cfg(test)]
mod tests;
