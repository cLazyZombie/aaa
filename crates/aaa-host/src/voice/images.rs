//! 음성은 파일 이름·URL·이미 올린 다른 프로젝트의 경로를 해석하지 않는다.
//! 그림은 한 요청 안에서 모두 확인하고, 웹과 같은 uploads 이름으로만 보낸다.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::de::{SeqAccess, Visitor};

use super::*;

const COUNT: usize = 8;
const TOTAL: usize = crate::task_attach::MAX_BYTES as usize;
pub(crate) const BODY_MAX: usize = TOTAL.div_ceil(3) * 4 + 64 * 1024;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Message {
    pub conversation_id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, deserialize_with = "encoded")]
    images: Vec<String>,
}

// 빈 문자열 수백만 개로 본문 제한보다 훨씬 큰 배열을 만들지 못하게 읽으며 센다.
fn encoded<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    struct Images;
    impl<'de> Visitor<'de> for Images {
        type Value = Vec<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("그림 1~8장의 base64 배열")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut images = Vec::new();
            while let Some(item) = seq.next_element()? {
                if images.len() == COUNT {
                    return Err(serde::de::Error::custom("그림은 8장까지다"));
                }
                images.push(item);
            }
            if images.is_empty() {
                return Err(serde::de::Error::custom("그림 배열이 비었다"));
            }
            Ok(images)
        }
    }
    d.deserialize_seq(Images)
}

impl Message {
    pub fn has_images(&self) -> bool {
        !self.images.is_empty()
    }

    pub fn decode(&mut self) -> Result<Vec<Vec<u8>>, VoiceError> {
        let mut left = TOTAL;
        let mut out = Vec::new();
        for (i, item) in std::mem::take(&mut self.images).into_iter().enumerate() {
            let too_large = || fail(413, "images_too_large", "그림 합계는 16 MiB까지다");
            if item.len() > left.div_ceil(3) * 4 {
                return Err(too_large());
            }
            let invalid = || fail(400, "invalid_image", format!("{}번째 그림의 내용이나 형식이 잘못됐다", i + 1));
            let bytes = STANDARD.decode(item).map_err(|_| invalid())?;
            left = left.checked_sub(bytes.len()).ok_or_else(too_large)?;
            if !picture(&bytes) {
                return Err(invalid());
            }
            if out.contains(&bytes) {
                return Err(fail(400, "duplicate_image", "같은 그림이 두 번 들어 있다"));
            }
            out.push(bytes);
        }
        Ok(out)
    }
}

// 파일 머리만 복사한 글·잘린 파일도 걸러낸다. 픽셀을 풀거나 다시 압축하지 않는다.
fn picture(b: &[u8]) -> bool {
    match aaa_common::util::image_extension(b) {
        Some("png") => png(&b[8..]),
        Some("jpg") => jpeg(&b[2..]),
        Some("gif") => gif(&b[6..]),
        Some("webp") => {
            let size = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
            size == b.len() - 8 && webp(&b[12..])
        }
        _ => false,
    }
}

fn png(mut data: &[u8]) -> bool {
    if !data.starts_with(b"\0\0\0\rIHDR") || data.len() < 25 || data[8..12] == [0; 4] || data[12..16] == [0; 4] {
        return false;
    }
    let mut pixels = false;
    while data.len() >= 12 {
        let len = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
        if len > data.len() - 12 {
            return false;
        }
        match &data[4..8] {
            b"IDAT" => pixels |= len > 0,
            b"IEND" => return pixels && len == 0 && data.len() == 12,
            _ => {}
        }
        data = &data[len + 12..];
    }
    false
}

fn jpeg(mut data: &[u8]) -> bool {
    let mut frame = false;
    while let Some([marker, rest @ ..]) = data.strip_prefix(&[0xff]) {
        if *marker == 0xff {
            data = &data[1..];
            continue;
        }
        if rest.len() < 2 {
            return false;
        }
        let len = u16::from_be_bytes([rest[0], rest[1]]) as usize;
        if len < 2 || len > rest.len() {
            return false;
        }
        match marker {
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                frame = len >= 11 && rest[3..5] != [0; 2] && rest[5..7] != [0; 2];
            }
            0xda => return frame && len >= 8 && rest.len() > len + 2 && rest.ends_with(&[0xff, 0xd9]),
            _ => {}
        }
        data = &rest[len..];
    }
    false
}

fn gif(mut data: &[u8]) -> bool {
    if data.len() < 7 || data[..2] == [0; 2] || data[2..4] == [0; 2] {
        return false;
    }
    let table = |flags: u8| if flags & 128 == 0 { 0 } else { 6 << (flags & 7) };
    let Some(blocks) = data.get(7 + table(data[4])..) else { return false };
    data = blocks;
    let mut pixels = false;
    loop {
        let start = match data {
            [0x3b] => return pixels,
            [0x21, _, ..] => 2,
            [0x2c, _, _, _, _, _, _, _, _, flags, ..] => {
                let start = 11 + table(*flags);
                if data.get(start).is_none_or(|n| *n == 0) {
                    return false;
                }
                pixels = true;
                start
            }
            _ => return false,
        };
        data = &data[start..];
        loop {
            let Some((&len, rest)) = data.split_first() else { return false };
            let Some(next) = rest.get(len as usize..) else { return false };
            data = next;
            if len == 0 {
                break;
            }
        }
    }
}

fn webp(mut data: &[u8]) -> bool {
    let mut pixels = false;
    while data.len() >= 8 {
        let len = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        if len > data.len() - 8 {
            return false;
        }
        let payload = &data[8..8 + len];
        pixels |= match &data[..4] {
            b"VP8 " => len > 10 && payload[3..6] == [0x9d, 1, 0x2a],
            b"VP8L" => len > 5 && payload[0] == 0x2f,
            b"ANMF" => len > 29 && matches!(&payload[16..20], b"VP8 " | b"VP8L" | b"ALPH"),
            _ => false,
        };
        let Some(rest) = data.get(8 + len + len % 2..) else { return false };
        data = rest;
    }
    pixels && data.is_empty()
}
