//! Windows ConPTY에 넣는 글(win32-input-mode, t-3449).
//!
//! ConPTY는 받은 글을 키 사건으로 바꾼다. 자판에 없는 기호(가운뎃점·말줄임표·화살표·긴 줄표·둥근 따옴표·이모지 등)는 Alt를
//! 떼는 사건에 글자를 싣는데, 누른 키만 읽는 프로그램(agy)에서는 그 글자가 사라진다. ConPTY는 시작할 때 `CSI ? 9001 h`로 키를
//! `CSI Vk ; Sc ; Uc ; Kd ; Cs ; Rc _` 꼴로 보내 달라고 한다. 그 요청이 있으면 ASCII와 한글 음절 밖의 글자를 이 꼴로 바꾼다.
//! ASCII(제어열 포함)와 한글 음절은 그대로 두어도 보통 키로 들어간다.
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
        let mut out = Vec::with_capacity(input.len());
        let mut rest = input.as_slice();
        loop {
            let (valid, bad) = match std::str::from_utf8(rest) {
                Ok(text) => (text, None),
                Err(error) => {
                    let text = std::str::from_utf8(&rest[..error.valid_up_to()]).expect("검사한 앞부분");
                    (text, Some(error.error_len()))
                }
            };
            for ch in valid.chars() {
                push_char(&mut out, ch);
            }
            rest = &rest[valid.len()..];
            match bad {
                None => return out,
                Some(None) => {
                    self.held = rest.to_vec();
                    return out;
                }
                // UTF-8이 아닌 바이트(옛 마우스 좌표 등)는 건드리지 않는다
                Some(Some(len)) => {
                    out.extend_from_slice(&rest[..len]);
                    rest = &rest[len..];
                }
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
    let mut units = [0; 2];
    let units = ch.encode_utf16(&mut units);
    for unit in units.iter() {
        out.extend_from_slice(format!("\x1b[0;0;{unit};1;0;1_").as_bytes());
    }
    // 두 단위로 나뉘는 글자는 누름만 보낸다: agy는 뗌까지 받으면 이모지를 두 번 넣는다
    if let [unit] = units {
        out.extend_from_slice(format!("\x1b[0;0;{unit};0;0;1_").as_bytes());
    }
}
