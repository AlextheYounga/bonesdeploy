use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;
use std::str;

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
fn terminal_upload_redraws_progress_around_remote_messages_and_finishes_once() -> anyhow::Result<()> {
    let mut display = UploadDisplay::new();
    let mut stdout = CapturedOutput::default();
    let mut remote = stdout.clone();

    display.progress(&mut stdout, true, "artifact", 1)?;
    display.remote_output(&mut stdout, &mut remote, "-> Staging release...\n")?;
    display.progress(&mut stdout, true, "artifact", 34)?;
    display.progress(&mut stdout, true, "artifact", 100)?;
    display.finish(&mut stdout)?;
    display.remote_output(&mut stdout, &mut remote, "Done\n")?;

    let bytes = stdout.0.borrow();
    let output = str::from_utf8(&bytes)?;
    assert_eq!(
        output,
        "\r\x1b[2KUploading artifact:   1%\r\x1b[2K-> Staging release...\n\
         Uploading artifact:   1%\r\x1b[2KUploading artifact:  34%\
         \r\x1b[2KUploading artifact: 100%\nDone\n"
    );
    Ok(())
}

#[test]
fn redirected_upload_output_reports_completion_without_percentage_spam() -> anyhow::Result<()> {
    let mut display = UploadDisplay::new();
    let mut stdout = Vec::new();
    let mut remote = Vec::new();
    display.progress(&mut stdout, false, "artifact", 0)?;
    display.progress(&mut stdout, false, "artifact", 50)?;
    display.remote_output(&mut stdout, &mut remote, "Staging\n")?;
    display.progress(&mut stdout, false, "artifact", 100)?;
    assert_eq!(stdout, b"Uploading artifact: 100%\n");
    assert_eq!(remote, b"Staging\n");
    Ok(())
}

#[test]
fn interrupted_upload_ends_the_active_progress_line() -> anyhow::Result<()> {
    let mut display = UploadDisplay::new();
    let mut stdout = Vec::new();
    display.progress(&mut stdout, true, "artifact", 34)?;
    display.finish(&mut stdout)?;
    display.finish(&mut stdout)?;
    assert_eq!(stdout, b"\r\x1b[2KUploading artifact:  34%\n");
    Ok(())
}
