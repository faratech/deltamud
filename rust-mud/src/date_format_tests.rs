//! Pins the date text and timestamps that players, log files and the database
//! see. Local dates are checked against the C library, because they reproduce
//! the C server's `asctime(localtime())`.

use crate::character::Character;
use crate::config::Config;
use crate::connection::Descriptor;
use crate::state::GameState;
use crate::types::{Class, ConnId, Race};
use std::ffi::CStr;

/// Recent instants, with both sides of the 2024 US clock changes, a leap day
/// and days that need padding.
const INSTANTS: [i64; 8] = [
    1_700_000_000,
    1_709_251_199,
    1_710_053_999,
    1_710_054_000,
    1_730_613_599,
    1_730_613_600,
    1_735_689_600,
    2_177_452_800,
];

fn c_local(unix: i64, format: &CStr) -> String {
    let mut text = [0u8; 64];
    // SAFETY: every pointer is valid for the call, and strftime is given the
    // buffer's real size.
    let written = unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        assert!(!libc::localtime_r(&unix, &mut parts).is_null());
        libc::strftime(
            text.as_mut_ptr().cast(),
            text.len(),
            format.as_ptr(),
            &parts,
        )
    };
    String::from_utf8(text[..written].to_vec()).unwrap()
}

fn unix_now() -> i64 {
    std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64
}

#[test]
fn utc_dates_keep_their_text() {
    for (unix, asctime) in [
        (-1, "Wed Dec 31 23:59:59 1969"),
        (0, "Thu Jan  1 00:00:00 1970"),
        (1_709_251_199, "Thu Feb 29 23:59:59 2024"),
        (1_730_613_600, "Sun Nov  3 06:00:00 2024"),
    ] {
        assert_eq!(crate::mail::fmt_asctime(unix), asctime);
        assert_eq!(crate::house::fmt_date(unix), asctime[..10]);
    }
}

#[test]
fn unrepresentable_dates_keep_their_fallback() {
    for unix in [i64::MIN, i64::MAX] {
        assert_eq!(crate::mail::fmt_asctime(unix), "Wed Dec 31 00:00:00 1969");
        assert_eq!(crate::house::fmt_date(unix), "Unknown");
        assert_eq!(crate::ban::ban_date_str(unix), "Unknown");
        assert_eq!(crate::cmd_wizard::ctime(unix), "unknown");
        assert_eq!(crate::cmd_informative::ctime_str(unix), "unknown\n");
    }
}

#[test]
fn local_dates_match_the_c_library() {
    for unix in INSTANTS {
        let asctime = c_local(unix, c"%a %b %e %H:%M:%S %Y");
        assert_eq!(crate::cmd_wizard::ctime(unix), asctime);
        assert_eq!(
            crate::cmd_informative::ctime_str(unix),
            format!("{asctime}\n")
        );
        assert_eq!(crate::ban::ban_date_str(unix), c_local(unix, c"%a %b %d"));
    }

    let root = std::env::temp_dir().join(format!("deltamud-dates-{}", std::process::id()));
    std::fs::create_dir_all(root.join("misc")).unwrap();
    std::fs::write(root.join("misc/bugs"), "").unwrap();
    let mut g = GameState::new(Config {
        lib_path: root.to_string_lossy().into_owned(),
        ..Config::default()
    });
    let conn = ConnId(1);
    g.descriptors
        .insert(conn, Descriptor::new(conn, "dates.test".to_string()));
    let mut ch = Character::new_player("Tester".to_string(), Class::Warrior, Race::Human);
    ch.desc = Some(conn);
    let id = g.create_char(ch);
    g.descriptors.get_mut(&conn).unwrap().character = Some(id);

    let before = unix_now();
    let board = crate::boards::board_timestamp();
    crate::cmd_wizard::do_date(&mut g, id, "", 0);
    crate::cmd_other::do_gen_write(&mut g, id, "a report", 0);
    let after = unix_now();

    let syslog = std::fs::read_to_string(root.join("syslog")).unwrap();
    let report = std::fs::read_to_string(root.join("misc/bugs")).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    let shown_at_some_second = |text: &str, format: &CStr| {
        (before..=after).any(|second| text.contains(&c_local(second, format)))
    };
    assert_eq!(board.len(), 24);
    assert!(
        shown_at_some_second(&board, c"%a %b %e %H:%M:%S %Y"),
        "{board}"
    );
    let output = &g.descriptors[&conn].outbuf;
    assert!(
        shown_at_some_second(
            output,
            c"Current machine time: %a %b %e %H:%M:%S %Y\r\nTo see"
        ),
        "{output}"
    );
    assert!(
        shown_at_some_second(&syslog, c"%b %e %H:%M:%S :: Tester bug"),
        "{syslog}"
    );
    assert!(
        shown_at_some_second(&report, c"Tester   (%b %e) ["),
        "{report}"
    );
}

/// The time zone is read once per process, so each one needs its own run.
#[test]
fn local_dates_follow_the_tz_variable() {
    for tz in ["EST5EDT,M3.2.0,M11.1.0", "America/New_York", "Asia/Kolkata"] {
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "date_format_tests::local_dates_match_the_c_library",
            ])
            .env("TZ", tz)
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success() && output.contains("1 passed"),
            "TZ={tz}: {output}"
        );
    }
}

#[test]
fn last_logon_is_stored_as_whole_unix_seconds() {
    let before = unix_now();
    let ch = Character::new_player("Tester".to_string(), Class::Warrior, Race::Human);
    let after = unix_now();
    let column = crate::database_compat::PLAYER_MAIN_COLUMNS
        .iter()
        .position(|column| *column == "last_logon")
        .unwrap();
    let stored = crate::database_compat::player_main_values(&ch, "hash", "")[column].clone();
    assert!((before..=after).any(|second| stored == mysql_async::Value::from(second)));
}
