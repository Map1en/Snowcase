use snowcase_core::CodePage;

#[cfg(windows)]
pub fn system_code_page() -> CodePage {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetACP() -> u32;
    }
    // SAFETY: the call takes nothing and only returns a number.
    CodePage::from_ansi(unsafe { GetACP() })
}

#[cfg(not(windows))]
pub fn system_code_page() -> CodePage {
    CodePage::Other
}
