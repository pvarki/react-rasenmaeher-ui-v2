//! The PIN prompt of a security key: a small modal Win32 dialog.

use std::cell::RefCell;

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{DLGTEMPLATE, DialogBoxIndirectParamW, EndDialog, GetDlgItemTextW},
};

const WS_POPUP: u32 = 0x8000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const DS_SETFONT: u32 = 0x40;
const DS_MODALFRAME: u32 = 0x80;
const DS_SETFOREGROUND: u32 = 0x200;
const DS_CENTER: u32 = 0x800;
const ES_PASSWORD: u32 = 0x20;
const ES_AUTOHSCROLL: u32 = 0x80;
const BS_DEFPUSHBUTTON: u32 = 0x1;
const WM_INITDIALOG: u32 = 0x110;
const WM_COMMAND: u32 = 0x111;
const IDOK: u16 = 1;
const IDCANCEL: u16 = 2;
const PIN_FIELD: u16 = 100;
/// The window class atoms of the dialog controls.
const BUTTON: u16 = 0x80;
const EDIT: u16 = 0x81;
const STATIC: u16 = 0x82;
/// A PIV PIN has at most 8 characters. The field takes a few more, so a wrong
/// PIN is not cut to a valid length.
const PIN_LIMIT: usize = 16;

thread_local! {
    /// The PIN of the open dialog. The dialog runs on the thread that asks.
    static ANSWER: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Ask the user for the PIN of a security key. Return `None` if the user
/// cancels. Any thread can call this: the dialog runs a message loop of its own.
// shortcut: the prompt is in English only, translate it when the security key leaves the prototype stage.
pub fn ask(text: &str) -> Option<String> {
    let template = template(text);
    ANSWER.with_borrow_mut(|answer| *answer = None);
    let shown = unsafe {
        DialogBoxIndirectParamW(
            GetModuleHandleW(std::ptr::null()),
            template.as_ptr().cast::<DLGTEMPLATE>(),
            std::ptr::null_mut(),
            Some(dialog),
            0,
        )
    };
    let pin = ANSWER.with_borrow_mut(Option::take);
    (shown == 1).then_some(pin).flatten()
}

unsafe extern "system" fn dialog(window: HWND, message: u32, wparam: WPARAM, _: LPARAM) -> isize {
    match message {
        // Windows puts the focus on the first control with a tab stop: the PIN field.
        WM_INITDIALOG => 1,
        WM_COMMAND => match (wparam & 0xffff) as u16 {
            IDOK => {
                let mut buffer = [0u16; PIN_LIMIT + 1];
                let length = unsafe {
                    GetDlgItemTextW(
                        window,
                        i32::from(PIN_FIELD),
                        buffer.as_mut_ptr(),
                        buffer.len() as i32,
                    )
                } as usize;
                let pin = String::from_utf16_lossy(&buffer[..length]);
                buffer.fill(0);
                if !pin.is_empty() {
                    ANSWER.with_borrow_mut(|answer| *answer = Some(pin));
                    unsafe { EndDialog(window, 1) };
                }
                1
            }
            IDCANCEL => {
                unsafe { EndDialog(window, 0) };
                1
            }
            _ => 0,
        },
        _ => 0,
    }
}

/// An in-memory DLGTEMPLATE with a text, a PIN field, and OK and Cancel.
/// The sizes are dialog units.
fn template(text: &str) -> Vec<u32> {
    let mut words: Vec<u16> = Vec::new();
    let push_u32 = |words: &mut Vec<u16>, value: u32| {
        words.push(value as u16);
        words.push((value >> 16) as u16);
    };
    let push_text = |words: &mut Vec<u16>, text: &str| {
        words.extend(text.encode_utf16());
        words.push(0);
    };
    push_u32(
        &mut words,
        WS_POPUP
            | WS_CAPTION
            | WS_SYSMENU
            | DS_MODALFRAME
            | DS_CENTER
            | DS_SETFONT
            | DS_SETFOREGROUND,
    );
    push_u32(&mut words, WS_EX_TOPMOST);
    // Four controls, then x, y, width and height.
    words.extend([4, 0, 0, 200, 72]);
    // No menu, the default class, the title, then the font.
    words.extend([0, 0]);
    push_text(&mut words, "OpenDefence");
    words.push(9);
    push_text(&mut words, "Segoe UI");
    let controls: [(u32, [u16; 4], u16, u16, &str); 4] = [
        (0, [7, 7, 186, 18], u16::MAX, STATIC, text),
        (
            WS_BORDER | WS_TABSTOP | ES_PASSWORD | ES_AUTOHSCROLL,
            [7, 28, 186, 13],
            PIN_FIELD,
            EDIT,
            "",
        ),
        (
            WS_TABSTOP | BS_DEFPUSHBUTTON,
            [89, 50, 50, 14],
            IDOK,
            BUTTON,
            "OK",
        ),
        (WS_TABSTOP, [143, 50, 50, 14], IDCANCEL, BUTTON, "Cancel"),
    ];
    for (style, [x, y, width, height], id, class, title) in controls {
        // Each DLGITEMTEMPLATE starts on a DWORD boundary.
        if words.len() % 2 == 1 {
            words.push(0);
        }
        push_u32(&mut words, WS_CHILD | WS_VISIBLE | style);
        push_u32(&mut words, 0);
        words.extend([x, y, width, height, id, 0xffff, class]);
        push_text(&mut words, title);
        // No creation data.
        words.push(0);
    }
    if words.len() % 2 == 1 {
        words.push(0);
    }
    words
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[low, high]| u32::from(*low) | (u32::from(*high) << 16))
        .collect()
}
