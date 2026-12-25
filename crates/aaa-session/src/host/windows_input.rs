//! 실제 ConPTY 자식이 받는 키 사건으로 글 입력을 본다(t-3449). agy처럼 누른 키의 글자만 읽는 프로그램을 흉내 낸다.

use super::*;
use aaa_proto::SpawnSpec;
use windows_sys::Win32::System::Console::{
    ENABLE_EXTENDED_FLAGS, ENABLE_VIRTUAL_TERMINAL_INPUT, GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW,
    STD_INPUT_HANDLE, SetConsoleMode,
};

const READER: &str = "AAA_TEST_KEY_READER";
const TEXT: &str = "\x1b[200~가·나…다→라—마「바」사“아”자✓차😀끝\x1b[201~";

/// 아래 시험이 PTY 안에서 이 시험만 다시 띄운다. 따로 돌면 아무것도 하지 않는다.
#[test]
fn key_reader() {
    let Some(out) = std::env::var_os(READER) else { return };
    // 글이 끝내 오지 않으면 스스로 끝난다. 남으면 session host와 시험도 끝나지 못한다.
    std::thread::spawn(|| {
        // fixed wait: 멈춘 자식을 끝내는 안전 상한
        std::thread::sleep(Duration::from_secs(25));
        std::process::exit(1);
    });
    let mut units = Vec::new();
    unsafe {
        let input = GetStdHandle(STD_INPUT_HANDLE);
        assert_ne!(SetConsoleMode(input, ENABLE_EXTENDED_FLAGS | ENABLE_VIRTUAL_TERMINAL_INPUT), 0);
        println!("key-reader-ready");
        'read: loop {
            let mut records: [INPUT_RECORD; 64] = std::mem::zeroed();
            let mut count = 0;
            assert_ne!(ReadConsoleInputW(input, records.as_mut_ptr(), records.len() as u32, &mut count), 0);
            for record in records[..count as usize].iter().filter(|r| u32::from(r.EventType) == KEY_EVENT) {
                let key = record.Event.KeyEvent;
                let unit = key.uChar.UnicodeChar;
                if key.bKeyDown == 0 || unit == 0 {
                    continue;
                }
                if unit == u16::from(b'\r') {
                    break 'read;
                }
                units.push(unit);
            }
            // 시험이 다음 글을 쓸 때를 안다
            println!("key-reader-got={};", units.len());
        }
    }
    std::fs::write(out, String::from_utf16(&units).unwrap()).unwrap();
}

#[tokio::test]
async fn typed_symbols_reach_a_program_that_reads_pressed_keys() {
    if !conpty_takes_split_keys() {
        return;
    }
    let root = std::env::temp_dir().join(format!("aaa-keys-{}", std::process::id()));
    let paths = SessionPaths::new(&root, "s");
    util::ensure_private_dir(&paths.dir).unwrap();
    util::ensure_private_dir(paths.sock.parent().unwrap()).unwrap();
    let got = root.join("got.txt");
    let token = aaa_test_support::token("windows-key-input");
    let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    let spec = SpecFile {
        id: "s".into(),
        token: token.clone(),
        boot_id: util::boot_id(),
        created_at_ms: util::now_ms(),
        label: None,
        colors: None,
        account_run: None,
        account_generation: None,
        spec: SpawnSpec {
            name: "keys".into(),
            argv: [&exe, "--exact", "host::windows_input::key_reader", "--nocapture"].map(str::to_owned).into(),
            cwd: None,
            env: vec![(READER.into(), got.to_string_lossy().into_owned())],
            cols: 80,
            rows: 24,
            role: None,
            harness: None,
            profile: None,
            resolved_profile: None,
        },
    };
    util::write_json(&paths.spec(), &spec).unwrap();
    // 기다림은 표지와 세션 종료로 끝난다. 30초는 멈췄을 때의 상한이다.
    let limit = Duration::from_secs(30);
    let dir = paths.dir.clone();
    let host = tokio::task::spawn_blocking(move || main_with_startup(dir, false));
    let talk = async {
        let stream = loop {
            match aaa_common::ipc::connect(&paths.sock).await {
                Ok(stream) => break stream,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        let (r, w) = tokio::io::split(stream);
        let (tx, mut rx) = (spawn_writer(w, MAX_FRAME), FrameRx::new(r, MAX_FRAME));
        tx.json(&SessionMsg::Hello { proto: SESSION_IPC, token }).await.unwrap();
        // 기호를 받은 뒤의 Esc와 Alt 키는 따로 쓴 채로 끝나도 바로 가야 한다. 앞 글이 자식에게 간 표지를 보고 다음 글을 쓴다.
        let long = "·…→—✓😀".repeat(40);
        let mut wanted = String::new();
        let mut mark = "key-reader-ready".to_owned();
        // 하나씩 따로 쓰는 Alt+글자(Backspace 포함)와 Alt+Esc
        let alt: Vec<String> = (' '..='\x7f').chain(['\x1b']).map(|key| format!("\x1b{key}")).collect();
        let mut writes: Vec<Vec<&str>> = [TEXT, "\x1b", "가", "라\x1b", &long].map(|data| vec![data]).into();
        writes.push(alt.iter().map(String::as_str).collect());
        writes.push(vec!["\r"]);
        for group in writes {
            loop {
                tx.json(&SessionMsg::Req { id: "screen".into(), body: SessionRequest::Screen }).await.unwrap();
                let shown = loop {
                    match rx.next().await.unwrap().unwrap_or_else(|| panic!("{mark}이 오기 전에 끝났다")) {
                        Incoming::Control(b) => {
                            if let SessionMsg::Res { result: Outcome::Ok(AgentResponse::Screen(s)), .. } =
                                serde_json::from_slice(&b).unwrap()
                            {
                                break s.lines.concat();
                            }
                        }
                        Incoming::Terminal(_) => {}
                    }
                };
                if shown.contains(&mark) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            for data in group {
                let body = SessionRequest::Input { data: B64(data.as_bytes().to_vec()) };
                tx.json(&SessionMsg::Req { id: "input".into(), body }).await.unwrap();
                wanted.push_str(data);
            }
            mark = format!("key-reader-got={};", wanted.encode_utf16().count());
        }
        while rx.next().await.is_ok_and(|m| m.is_some()) {}
        wanted
    };
    let wanted = tokio::time::timeout(limit, talk).await.expect("자식이 글을 받고 끝나지 않았다");
    tokio::time::timeout(limit, host).await.expect("session host가 끝나지 않았다").unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(&got).unwrap() + "\r", wanted);
    std::fs::remove_dir_all(&root).unwrap();
}
