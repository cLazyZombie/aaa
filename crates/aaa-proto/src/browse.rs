//! 파일 화면(t-3706): 저장소 main·thread 작업 폴더·project 폴더의 트리와 파일을 읽기만 한다.
//! host가 고른 자리(`FilePlace`)를 agent가 읽을 뿌리(`BrowseRoot`)로 바꾸어 보낸다. 경로는 늘 뿌리 기준이고 `/`로 나눈다.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::FileInfo;

/// agent 기능 이름. 알린 agent에만 `BrowseDir`·`BrowseFind`·`BrowseOpen`·`BrowseRead`를 보낸다
pub const BROWSE_FEATURE: &str = "browse.v1";
/// 폴더 한 단계에서 보이는 항목 수
pub const BROWSE_MAX_ENTRIES: usize = 2000;
/// 이름 찾기가 돌려주는 파일 수
pub const BROWSE_MAX_FOUND: usize = 200;

/// 웹이 고른 자리
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum FilePlace {
    /// 프로젝트 저장소의 origin 기본 branch(커밋된 파일만)
    Main { repo: String },
    /// thread 작업 폴더(디스크)
    Thread { thread: String },
    /// host 머신의 project 폴더(디스크)
    Project,
}

/// agent가 읽을 뿌리
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum BrowseRoot {
    /// 저장소 checkout의 origin 기본 branch git 객체
    Tree { repo: String },
    /// 디스크 폴더. agent의 허용 폴더 안이어야 한다
    Dir { dir: String },
}

/// 고를 수 있는 저장소
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BrowseRepo {
    pub repo: String,
    pub machine: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BrowseEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub dir: bool,
    #[ts(type = "number")]
    pub size: u64,
    /// `.gitignore`에 걸렸다
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub ignored: bool,
    /// 비밀값 파일: 이름만 보이고 열지 않는다
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub secret: bool,
    /// 뿌리 밖을 가리키는 링크: 이름만 보이고 열지 않는다
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub outside: bool,
}

/// 폴더 한 단계(폴더 먼저, 이름순)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BrowseListing {
    pub entries: Vec<BrowseEntry>,
    pub truncated: bool,
    /// main이면 읽은 commit과 그 시각
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub committed_ms: Option<u64>,
    /// 디스크 폴더의 맨 위 단계에만: 이 폴더가 git 저장소의 아래 폴더면 저장소 기준 경로(`web/`). thread diff의 경로가 저장소 기준이다
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub prefix: Option<String>,
}

/// 연 파일. `secret`·`outside`면 크기와 이름뿐이고 읽기 경로가 없다
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BrowseFile {
    pub info: FileInfo,
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub outside: bool,
    /// main이면 읽은 commit
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub commit: Option<String>,
}
