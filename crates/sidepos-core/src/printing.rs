//! Sending raw ESC/POS bytes to a receipt printer.
//!
//! A *print target* is a string stored in the settings:
//! - `printer:NAME` — a printer installed in the operating system. On Windows the bytes go through the
//!   print spooler as a RAW job (no driver rendering), on macOS/Linux through CUPS (`lp -o raw`).
//! - anything else — a file or device path (`/dev/usb/lp0`, `\\.\COM3`, `LPT1`, a plain file).
//! - empty — nothing configured; the app saves the last receipt to a file instead.

use crate::{Error, Result};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrintTarget {
    /// A printer queue known to the operating system.
    Queue(String),
    /// A device node or file written to directly.
    File(PathBuf),
}

impl PrintTarget {
    /// `Ok(None)` for an empty setting.
    pub fn parse(setting: &str) -> Result<Option<PrintTarget>> {
        let s = setting.trim();
        if s.is_empty() {
            return Ok(None);
        }
        if s.len() >= 8 && s[..8].eq_ignore_ascii_case("printer:") {
            let name = s[8..].trim();
            if name.is_empty() {
                return Err(Error::Invalid("printer name is missing after 'printer:'".into()));
            }
            return Ok(Some(PrintTarget::Queue(name.to_string())));
        }
        Ok(Some(PrintTarget::File(PathBuf::from(s))))
    }

    /// The setting string for this target.
    pub fn to_setting(&self) -> String {
        match self {
            PrintTarget::Queue(n) => format!("printer:{n}"),
            PrintTarget::File(p) => p.display().to_string(),
        }
    }
}

/// Sends the bytes to the target.
pub fn send(target: &PrintTarget, bytes: &[u8]) -> Result<()> {
    match target {
        PrintTarget::File(p) => crate::receipt::write_raw(p, bytes),
        PrintTarget::Queue(name) => send_to_queue(name, bytes),
    }
}

/// Names of the printers installed in the operating system, sorted.
pub fn list_printers() -> Result<Vec<String>> {
    let mut v = list_queues()?;
    v.sort();
    v.dedup();
    Ok(v)
}

/// A short page that shows whether the printer, paper width and cut work.
pub fn test_page(cols: usize) -> Vec<u8> {
    let rule = "-".repeat(cols);
    let text = format!("{rule}\nsidePos test page\nPaper width: {cols} columns\nAbc 123 {:.2}\n{rule}\n", 1234.5);
    let mut b: Vec<u8> = vec![0x1B, 0x40];
    b.extend(text.bytes());
    b.extend([0x1B, 0x64, 4, 0x1D, 0x56, 0x42, 0]);
    b
}

// ---------------------------------------------------------------- CUPS (macOS, Linux, other Unix)

/// Pipes the bytes into `<program> -d <queue> -o raw`. `program` is normally just `lp`.
pub fn send_via_cups(program: &str, queue: &str, bytes: &[u8]) -> Result<()> {
    let mut child = Command::new(program)
        .args(["-d", queue, "-o", "raw"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::Io(std::io::Error::new(e.kind(), format!("the CUPS '{program}' command was not found: install CUPS or print to a device path instead")))
            } else {
                Error::Io(e)
            }
        })?;
    {
        let mut stdin = child.stdin.take().expect("piped stdin");
        // A printer that rejects the job may close the pipe early; the exit status below tells why.
        let _ = stdin.write_all(bytes);
    }
    let out = child.wait_with_output()?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(Error::Io(std::io::Error::other(if msg.is_empty() { format!("printing to '{queue}' failed ({})", out.status) } else { msg })))
    }
}

/// Queue names reported by `<program> -e` (CUPS destinations), one per line.
pub fn list_via_cups(program: &str) -> Result<Vec<String>> {
    let out = Command::new(program).arg("-e").output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::Io(std::io::Error::new(e.kind(), format!("the CUPS '{program}' command was not found")))
        } else {
            Error::Io(e)
        }
    })?;
    if !out.status.success() {
        return Err(Error::Io(std::io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string())));
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

#[cfg(not(windows))]
fn send_to_queue(name: &str, bytes: &[u8]) -> Result<()> {
    send_via_cups("lp", name, bytes)
}

#[cfg(not(windows))]
fn list_queues() -> Result<Vec<String>> {
    list_via_cups("lpstat")
}

// ---------------------------------------------------------------- Windows print spooler

#[cfg(windows)]
fn send_to_queue(name: &str, bytes: &[u8]) -> Result<()> {
    win::send(name, bytes)
}

#[cfg(windows)]
fn list_queues() -> Result<Vec<String>> {
    win::list()
}

#[cfg(windows)]
mod win {
    use crate::{Error, Result};
    use windows_sys::Win32::Graphics::Printing::*;

    // windows-sys hides OpenPrinterW behind extra feature flags (its signature mentions a GDI
    // struct). We always pass NULL for the defaults argument, so declare the one function here
    // instead of depending on how those features are resolved.
    #[link(name = "winspool")]
    unsafe extern "system" {
        fn OpenPrinterW(name: *const u16, handle: *mut PRINTER_HANDLE, defaults: *const core::ffi::c_void) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn last_error(what: &str) -> Error {
        let e = std::io::Error::last_os_error();
        Error::Io(std::io::Error::new(e.kind(), format!("{what}: {e}")))
    }

    /// One RAW job: the bytes reach the printer untouched, which is what ESC/POS needs.
    pub fn send(name: &str, bytes: &[u8]) -> Result<()> {
        let printer_name = wide(name);
        let mut handle = PRINTER_HANDLE::default();
        // SAFETY: plain winspool calls with valid, NUL-terminated UTF-16 strings that outlive them.
        unsafe {
            if OpenPrinterW(printer_name.as_ptr(), &mut handle, std::ptr::null()) == 0 {
                return Err(last_error(&format!("cannot open printer '{name}'")));
            }
            let doc_name = wide("sidePos receipt");
            let datatype = wide("RAW");
            let info = DOC_INFO_1W {
                pDocName: doc_name.as_ptr() as *mut u16,
                pOutputFile: std::ptr::null_mut(),
                pDatatype: datatype.as_ptr() as *mut u16,
            };
            let result = (|| {
                if StartDocPrinterW(handle, 1, &info) == 0 {
                    return Err(last_error("cannot start the print job"));
                }
                if StartPagePrinter(handle) == 0 {
                    let e = last_error("cannot start the page");
                    EndDocPrinter(handle);
                    return Err(e);
                }
                let mut written = 0u32;
                let ok = WritePrinter(handle, bytes.as_ptr() as *const core::ffi::c_void, bytes.len() as u32, &mut written);
                let err = if ok == 0 || written as usize != bytes.len() { Some(last_error("the printer did not accept all data")) } else { None };
                EndPagePrinter(handle);
                EndDocPrinter(handle);
                match err { Some(e) => Err(e), None => Ok(()) }
            })();
            ClosePrinter(handle);
            result
        }
    }

    pub fn list() -> Result<Vec<String>> {
        let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        let (mut needed, mut count) = (0u32, 0u32);
        // SAFETY: first call only asks how many bytes are needed; second fills an 8-byte aligned buffer of that size.
        unsafe {
            EnumPrintersW(flags, std::ptr::null(), 4, std::ptr::null_mut(), 0, &mut needed, &mut count);
            if needed == 0 {
                return Ok(vec![]);
            }
            let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
            if EnumPrintersW(flags, std::ptr::null(), 4, buf.as_mut_ptr() as *mut u8, needed, &mut needed, &mut count) == 0 {
                return Err(last_error("cannot list printers"));
            }
            let infos = std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_4W, count as usize);
            let mut names = Vec::with_capacity(infos.len());
            for i in infos {
                if i.pPrinterName.is_null() { continue; }
                let mut len = 0;
                while *i.pPrinterName.add(len) != 0 { len += 1; }
                names.push(String::from_utf16_lossy(std::slice::from_raw_parts(i.pPrinterName, len)));
            }
            Ok(names)
        }
    }
}

/// ESC p 0 25 250: pulse pin 2 of the printer's drawer port (the usual RJ11 cash drawer).
pub const DRAWER_KICK: [u8; 5] = [0x1B, 0x70, 0x00, 0x19, 0xFA];

/// Printing preferences stored in the settings table.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintSettings {
    pub target: Option<PrintTarget>,
    pub paper_mm: u32,
    pub lang: crate::receipt::Lang,
}

impl crate::Database {
    pub fn print_settings(&self) -> Result<PrintSettings> {
        let paper = self.get_setting("paper_mm")?;
        Ok(PrintSettings {
            target: PrintTarget::parse(&self.get_setting("printer_target")?)?,
            paper_mm: if paper == "80" { 80 } else { 58 },
            // until a receipt language is chosen, receipts follow the interface language
            lang: match self.get_setting("receipt_lang")?.as_str() {
                "" => self.ui_lang(),
                other => crate::receipt::Lang::parse(other),
            },
        })
    }

    /// Whether a printed receipt with a cash payment also opens the cash drawer.
    pub fn drawer_kick_enabled(&self) -> Result<bool> {
        Ok(self.get_setting("drawer_kick")? == "1")
    }

    pub fn set_drawer_kick(&mut self, on: bool) -> Result<()> {
        self.set_setting("drawer_kick", if on { "1" } else { "0" })
    }

    pub fn set_print_settings(&mut self, target: &str, paper_mm: u32, lang: crate::receipt::Lang) -> Result<()> {
        if !matches!(paper_mm, 58 | 80) {
            return Err(Error::Invalid("paper width must be 58 or 80 mm".into()));
        }
        PrintTarget::parse(target)?; // reject malformed values before saving
        self.set_setting("printer_target", target.trim())?;
        self.set_setting("paper_mm", &paper_mm.to_string())?;
        self.set_setting("receipt_lang", lang.code())?;
        Ok(())
    }
}

impl PrintSettings {
    /// Bytes for this receipt in the configured language and paper width.
    pub fn render(&self, r: &crate::receipt::Receipt) -> Result<Vec<u8>> {
        r.to_print_bytes(self.paper_mm, self.lang)
    }

    /// Renders and sends the receipt to the configured target.
    pub fn print(&self, r: &crate::receipt::Receipt) -> Result<()> {
        let target = self.target.as_ref().ok_or_else(|| Error::Invalid("no printer configured".into()))?;
        send(target, &self.render(r)?)
    }

    /// Sends only the drawer pulse to the configured printer.
    pub fn open_drawer(&self) -> Result<()> {
        let target = self.target.as_ref().ok_or_else(|| Error::Invalid("no printer configured".into()))?;
        send(target, &DRAWER_KICK)
    }

    /// A short test page; in Arabic mode it includes an Arabic line so the raster path is checked too.
    pub fn test_bytes(&self) -> Result<Vec<u8>> {
        if self.lang == crate::receipt::Lang::Ar {
            use crate::receipt::{paper_dots, Row};
            let rows = vec![
                Row::Center("sidePos".into()),
                Row::Center("اختبار الطباعة".into()),
                Row::Pair("المجموع".into(), "123.45".into()),
                Row::Rule,
            ];
            let mut b = vec![0x1B, 0x40];
            b.extend(crate::raster::render(&rows, true, paper_dots(self.paper_mm))?.to_escpos());
            b.extend([0x1B, 0x64, 4, 0x1D, 0x56, 0x42, 0]);
            Ok(b)
        } else {
            Ok(test_page(crate::receipt::paper_cols(self.paper_mm)))
        }
    }
}
