use sidepos_core::printing::*;
use std::path::PathBuf;

#[test]
fn targets_parse_into_queues_files_or_nothing() {
    assert_eq!(PrintTarget::parse("").unwrap(), None);
    assert_eq!(PrintTarget::parse("   ").unwrap(), None);
    assert_eq!(PrintTarget::parse("printer:EPSON TM-T20").unwrap(), Some(PrintTarget::Queue("EPSON TM-T20".into())));
    assert_eq!(PrintTarget::parse("  PRINTER: Xprinter  ").unwrap(), Some(PrintTarget::Queue("Xprinter".into())));
    assert_eq!(PrintTarget::parse("/dev/usb/lp0").unwrap(), Some(PrintTarget::File(PathBuf::from("/dev/usb/lp0"))));
    assert_eq!(PrintTarget::parse(r"\\.\COM3").unwrap(), Some(PrintTarget::File(PathBuf::from(r"\\.\COM3"))));
    assert!(PrintTarget::parse("printer:").is_err());
    assert!(PrintTarget::parse("printer:   ").is_err());
    for s in ["printer:EPSON TM-T20", "/dev/usb/lp0"] {
        assert_eq!(PrintTarget::parse(s).unwrap().unwrap().to_setting(), s);
    }
}

#[test]
fn file_targets_receive_the_exact_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("lp0");
    let bytes = vec![0x1B, 0x40, b'h', b'i', 0x00, 0xFF, 0x1D, 0x56, 0x42, 0];
    send(&PrintTarget::File(p.clone()), &bytes).unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), bytes);
}

#[test]
fn test_page_is_an_escpos_job_that_initialises_prints_and_cuts() {
    let b = test_page(32);
    assert_eq!(&b[..2], &[0x1B, 0x40]);
    assert!(b.ends_with(&[0x1D, 0x56, 0x42, 0]));
    let text = String::from_utf8_lossy(&b).to_string();
    assert!(text.contains("sidePos test page") && text.contains("32 columns"));
    assert!(text.lines().any(|l| l == "-".repeat(32)));
}

#[cfg(unix)]
mod cups {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Writing a script and then running it must not overlap with another test forking a process,
    /// or Linux refuses to run it ("Text file busy"). So these tests take turns.
    fn lock() -> std::sync::MutexGuard<'static, ()> {
        static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
        L.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn script(dir: &std::path::Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.display().to_string()
    }

    #[test]
    fn lp_gets_the_queue_name_raw_option_and_the_exact_bytes() {
        let _g = lock();
        let dir = tempfile::tempdir().unwrap();
        let lp = script(dir.path(), "lp", r#"echo "$@" > "$0.args"; cat > "$0.stdin""#);
        let bytes: Vec<u8> = (0u8..=255).collect(); // every byte value must survive
        send_via_cups(&lp, "EPSON TM-T20", &bytes).unwrap();
        assert_eq!(std::fs::read_to_string(format!("{lp}.args")).unwrap().trim(), "-d EPSON TM-T20 -o raw");
        assert_eq!(std::fs::read(format!("{lp}.stdin")).unwrap(), bytes);
    }

    #[test]
    fn a_failing_lp_reports_its_own_message() {
        let _g = lock();
        let dir = tempfile::tempdir().unwrap();
        let lp = script(dir.path(), "lp", r#"cat > /dev/null; echo "lp: The printer or class does not exist." >&2; exit 1"#);
        let err = send_via_cups(&lp, "Nope", b"x").unwrap_err().to_string();
        assert!(err.contains("does not exist"), "{err}");
        let silent = script(dir.path(), "lp2", "cat > /dev/null; exit 4");
        assert!(send_via_cups(&silent, "Nope", b"x").unwrap_err().to_string().contains("failed"));
    }

    #[test]
    fn a_missing_cups_is_explained() {
        let _g = lock();
        let err = send_via_cups("/definitely/not/here/lp", "Q", b"x").unwrap_err().to_string();
        assert!(err.contains("CUPS") && err.contains("not found"), "{err}");
        assert!(list_via_cups("/definitely/not/here/lpstat").is_err());
    }

    #[test]
    fn printer_listing_reads_one_queue_per_line() {
        let _g = lock();
        let dir = tempfile::tempdir().unwrap();
        let lpstat = script(dir.path(), "lpstat", r#"[ "$1" = "-e" ] && printf 'Receipt_Printer\n\nOffice\n'"#);
        assert_eq!(list_via_cups(&lpstat).unwrap(), ["Receipt_Printer", "Office"]);
        let broken = script(dir.path(), "lpstat2", r#"echo "lpstat: Scheduler is not running" >&2; exit 1"#);
        assert!(list_via_cups(&broken).unwrap_err().to_string().contains("Scheduler"));
    }
}

mod settings {
    use sidepos_core::Database;
    use sidepos_core::printing::PrintTarget;
    use sidepos_core::receipt::Lang;

    #[test]
    fn defaults_and_roundtrip() {
        let mut db = Database::open_in_memory().unwrap();
        let s = db.print_settings().unwrap();
        assert_eq!((s.target, s.paper_mm, s.lang), (None, 58, Lang::En));
        db.set_print_settings("printer:POS-80", 80, Lang::Ar).unwrap();
        let s = db.print_settings().unwrap();
        assert_eq!(s.target, Some(PrintTarget::Queue("POS-80".into())));
        assert_eq!((s.paper_mm, s.lang), (80, Lang::Ar));
    }

    #[test]
    fn bad_values_are_rejected_and_nothing_is_saved() {
        let mut db = Database::open_in_memory().unwrap();
        assert!(db.set_print_settings("printer:", 58, Lang::En).is_err());
        assert!(db.set_print_settings("", 70, Lang::En).is_err());
        assert_eq!(db.get_setting("paper_mm").unwrap(), "");
    }

    #[test]
    fn print_without_target_fails_and_file_target_gets_bytes() {
        let mut db = Database::open_in_memory().unwrap();
        let s = db.print_settings().unwrap();
        let rc = sidepos_core::receipt::Receipt {
            shop_name: "Shop".into(), footer: "Bye".into(), currency: "DZD".into(), receipt_no: "R1".into(),
            created_at: "2026-12-22T10:00:00".into(), status: "completed".into(), lines: vec![],
            payments: vec![], total: 0, change: 0, tax: vec![], credit: 0, customer: None,
        };
        assert!(s.print(&rc).is_err());
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("out.bin");
        db.set_print_settings(f.to_str().unwrap(), 58, Lang::Ar).unwrap();
        let s = db.print_settings().unwrap();
        s.print(&rc).unwrap();
        let got = std::fs::read(&f).unwrap();
        assert!(got.windows(4).any(|w| w == [0x1D, 0x76, 0x30, 0]), "Arabic must be raster");
        assert!(!s.test_bytes().unwrap().is_empty());
    }
}
