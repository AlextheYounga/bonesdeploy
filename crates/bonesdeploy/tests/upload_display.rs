use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;

use bonesdeploy::ui::UploadDisplay;

#[derive(Clone, Default)]
struct CapturedOutput(Rc<RefCell<Vec<u8>>>);

impl Write for CapturedOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn terminal_upload_redraws_progress_around_remote_messages_and_finishes_once() {
    let mut display = UploadDisplay::new();
    let mut stdout = CapturedOutput::default();
    let mut remote = stdout.clone();

    display.progress(&mut stdout, true, "artifact", 1).unwrap();
    display.remote_output(&mut stdout, &mut remote, "-> Staging release...\n").unwrap();
    display.progress(&mut stdout, true, "artifact", 34).unwrap();
    display.progress(&mut stdout, true, "artifact", 100).unwrap();
    display.finish(&mut stdout).unwrap();
    display.remote_output(&mut stdout, &mut remote, "Done\n").unwrap();

    let bytes = stdout.0.borrow();
    let output = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(
        output,
        "\r\x1b[2KUploading artifact:   1%\r\x1b[2K-> Staging release...\n\
         Uploading artifact:   1%\r\x1b[2KUploading artifact:  34%\
         \r\x1b[2KUploading artifact: 100%\nDone\n"
    );
}

#[test]
fn redirected_upload_output_reports_completion_without_percentage_spam() {
    let mut display = UploadDisplay::new();
    let mut stdout = Vec::new();
    let mut remote = Vec::new();
    display.progress(&mut stdout, false, "artifact", 0).unwrap();
    display.progress(&mut stdout, false, "artifact", 50).unwrap();
    display.remote_output(&mut stdout, &mut remote, "Staging\n").unwrap();
    display.progress(&mut stdout, false, "artifact", 100).unwrap();
    assert_eq!(stdout, b"Uploading artifact: 100%\n");
    assert_eq!(remote, b"Staging\n");
}

#[test]
fn interrupted_upload_ends_the_active_progress_line() {
    let mut display = UploadDisplay::new();
    let mut stdout = Vec::new();
    display.progress(&mut stdout, true, "artifact", 34).unwrap();
    display.finish(&mut stdout).unwrap();
    display.finish(&mut stdout).unwrap();
    assert_eq!(stdout, b"\r\x1b[2KUploading artifact:  34%\n");
}
