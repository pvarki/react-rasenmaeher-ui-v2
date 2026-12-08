//! The PIN prompt of a security key.

use std::sync::mpsc;

use gtk::{
    ButtonsType, DialogFlags, Entry, InputPurpose, MessageDialog, MessageType, ResponseType, glib,
    prelude::{BoxExt, DialogExt, EntryExt, GtkWindowExt, WidgetExt},
};

/// Ask the user for the PIN of a security key. Return `None` if the user
/// cancels. Any thread can call this: the dialog runs on the GTK thread.
// shortcut: the prompt is in English only, translate it when the security key leaves the prototype stage.
pub fn ask(text: &str) -> Option<String> {
    let context = glib::MainContext::default();
    if context.is_owner() {
        return dialog(text);
    }
    let (answer, reply) = mpsc::channel();
    let text = text.to_owned();
    context.invoke(move || {
        let _ = answer.send(dialog(&text));
    });
    reply.recv().ok().flatten()
}

fn dialog(text: &str) -> Option<String> {
    let dialog = MessageDialog::new(
        None::<&gtk::Window>,
        DialogFlags::MODAL,
        MessageType::Question,
        ButtonsType::OkCancel,
        text,
    );
    dialog.set_title("OpenDefence");
    dialog.set_keep_above(true);
    dialog.set_default_response(ResponseType::Ok);
    let entry = Entry::builder()
        .visibility(false)
        .input_purpose(InputPurpose::Pin)
        .activates_default(true)
        .build();
    dialog.content_area().pack_end(&entry, false, false, 6);
    dialog.show_all();
    let response = dialog.run();
    let pin = entry.text().to_string();
    dialog.close();
    (response == ResponseType::Ok && !pin.is_empty()).then_some(pin)
}
