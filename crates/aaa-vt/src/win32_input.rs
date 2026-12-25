//! Windows ConPTY에 넣는 글(win32-input-mode, t-3449).
//!
//! ConPTY는 받은 글을 키 사건으로 바꾼다. 자판에 없는 기호(가운뎃점·말줄임표·화살표·긴 줄표·둥근 따옴표·이모지 등)는 Alt를
//! 떼는 사건에 글자를 싣는데, 누른 키만 읽는 프로그램(agy)에서는 그 글자가 사라진다. ConPTY는 시작할 때 `CSI ? 9001 h`로 키를
//! `CSI Vk ; Sc ; Uc ; Kd ; Cs ; Rc _` 꼴로 보내 달라고 한다. 그 요청이 있으면 ASCII와 한글 음절 밖의 글자를 이 꼴로 바꾼다.
//! ASCII(제어열 포함)와 한글 음절은 그대로 두어도 보통 키로 들어간다.
//!
//! ConPTY는 이 꼴을 한 번 받으면 쓰기 끝의 덜 끝난 열을 키로 보지 않고 다음 글까지 붙든다(Windows Terminal
//! `StateMachine::ProcessString`·`_EventEscape`). 그 뒤 따로 누른 Esc와 일부 Alt 키가 사라지거나 뒤 글까지 삼키므로, 쓰기 끝에서
//! 열의 시작으로 읽히는 키(`TAIL_KEYS`)도 같은 꼴로 보낸다.
//!
//! 형식은 Windows Terminal의 명세(doc/specs/#4999, MIT)를 따른다. wezterm(MIT)도 같은 꼴로 보낸다.

/// 글을 ConPTY가 읽을 입력으로 바꾼다. 쓰기 경계에 걸린 UTF-8 글자는 다음 쓰기까지 붙든다.
#[derive(Default)]
pub struct Win32Input {
    held: Vec<u8>,
}

impl Win32Input {
    pub fn encode(&mut self, data: &[u8]) -> Vec<u8> {
        let mut input = std::mem::take(&mut self.held);
        input.extend_from_slice(data);
        let key = TAIL_KEYS.iter().find(|(tail, _)| input.ends_with(tail));
        if let Some((tail, _)) = key {
            input.truncate(input.len() - tail.len());
        }
        let mut out = Vec::with_capacity(input.len());
        self.held = push_text(&mut out, &input);
        if let Some((_, key)) = key {
            // 끝이 ASCII이므로 앞에 덜 온 글자는 이어질 수 없다
            out.append(&mut self.held);
            out.extend_from_slice(key);
        }
        out
    }
}

/// 쓰기 끝에 남으면 ConPTY가 붙드는 키와, 붙들지 않을 때 ConPTY가 만드는 누름·뗌
const TAIL_KEYS: [(&[u8], &[u8]); 10] = [
    // Alt를 실은 Esc 키는 ConPTY가 버린다. 두 바이트가 가도록 Esc를 두 번 보낸다
    (b"\x1b\x1b", b"\x1b[27;1;27;1;0;1_\x1b[27;1;27;0;0;1_\x1b[27;1;27;1;0;1_\x1b[27;1;27;0;0;1_"),
    (b"\x1b", b"\x1b[27;1;27;1;0;1_\x1b[27;1;27;0;0;1_"),
    (b"\x1b\x7f", b"\x1b[8;14;8;1;2;1_\x1b[8;14;8;0;2;1_"),
    (b"\x1b[", b"\x1b[219;26;91;1;2;1_\x1b[219;26;91;0;2;1_"),
    (b"\x1b]", b"\x1b[221;27;93;1;2;1_\x1b[221;27;93;0;2;1_"),
    (b"\x1bO", b"\x1b[79;24;79;1;18;1_\x1b[79;24;79;0;18;1_"),
    (b"\x1bP", b"\x1b[80;25;80;1;18;1_\x1b[80;25;80;0;18;1_"),
    (b"\x1bX", b"\x1b[88;45;88;1;18;1_\x1b[88;45;88;0;18;1_"),
    (b"\x1b^", b"\x1b[54;7;94;1;18;1_\x1b[54;7;94;0;18;1_"),
    (b"\x1b_", b"\x1b[189;12;95;1;18;1_\x1b[189;12;95;0;18;1_"),
];

/// 글을 바꿔 넣고, 끝에서 덜 온 UTF-8 글자를 돌려준다.
fn push_text(out: &mut Vec<u8>, input: &[u8]) -> Vec<u8> {
    let mut rest = input;
    loop {
        let (valid, bad) = match std::str::from_utf8(rest) {
            Ok(text) => (text, None),
            Err(error) => {
                let text = std::str::from_utf8(&rest[..error.valid_up_to()]).expect("검사한 앞부분");
                (text, Some(error.error_len()))
            }
        };
        for ch in valid.chars() {
            push_char(out, ch);
        }
        rest = &rest[valid.len()..];
        match bad {
            None => return Vec::new(),
            Some(None) => return rest.to_vec(),
            // UTF-8이 아닌 바이트(옛 마우스 좌표 등)는 건드리지 않는다
            Some(Some(len)) => {
                out.extend_from_slice(&rest[..len]);
                rest = &rest[len..];
            }
        }
    }
}

fn push_char(out: &mut Vec<u8>, ch: char) {
    let mut buf = [0; 4];
    if ch.is_ascii() || ('가'..='힣').contains(&ch) {
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        return;
    }
    // 뗌은 보내지 않는다: agy는 뗌까지 받으면 이모지를 두 번 넣고, 잰 프로그램(cmd·PowerShell·Claude·crossterm)은 뗌 없이 받았다
    for unit in ch.encode_utf16(&mut [0; 2]) {
        out.extend_from_slice(format!("\x1b[0;0;{unit};1;0;1_").as_bytes());
    }
}
