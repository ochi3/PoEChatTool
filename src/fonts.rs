use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::{fs::File, os::windows::io::AsRawHandle, sync::OnceLock};

static JAPANESE: OnceLock<Option<&'static [u8]>> = OnceLock::new();

pub fn install(ctx: &egui::Context) {
    let bytes = JAPANESE.get_or_init(|| {
        [
            "C:/Windows/Fonts/meiryo.ttc",
            "C:/Windows/Fonts/msgothic.ttc",
            "C:/Windows/Fonts/YuGothR.ttc",
        ]
        .iter()
        .find_map(|path| map_font(path))
    });
    if let Some(bytes) = bytes {
        let mut fonts = FontDefinitions::empty();
        fonts
            .font_data
            .insert("japanese".into(), FontData::from_static(bytes).into());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.insert(family, vec!["japanese".into()]);
        }
        ctx.set_fonts(fonts);
    }
}

fn map_font(path: &str) -> Option<&'static [u8]> {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileMappingW(
            file: *mut c_void,
            attributes: *const c_void,
            protection: u32,
            high: u32,
            low: u32,
            name: *const u16,
        ) -> *mut c_void;
        fn MapViewOfFile(
            mapping: *mut c_void,
            access: u32,
            high: u32,
            low: u32,
            size: usize,
        ) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    let file = File::open(path).ok()?;
    let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
    if len == 0 {
        return None;
    }
    // システムフォントを読み取り専用で共有し、FontVecによる全体複製を防ぐ。
    // eguiが保持する静的参照に合わせ、この一度だけのマッピングはプロセス終了まで維持する。
    unsafe {
        let mapping = CreateFileMappingW(
            file.as_raw_handle(),
            std::ptr::null(),
            0x02,
            0,
            0,
            std::ptr::null(),
        );
        if mapping.is_null() {
            return None;
        }
        let view = MapViewOfFile(mapping, 0x04, 0, 0, len);
        CloseHandle(mapping);
        if view.is_null() {
            None
        } else {
            Some(std::slice::from_raw_parts(view.cast(), len))
        }
    }
}
