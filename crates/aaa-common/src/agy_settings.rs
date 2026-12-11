//! 공식 agy 개인 구독을 쓰는 실행 머신의 설정 검사.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{fs::File, io::Read, path::Path};

const MAX_SETTINGS_BYTES: u64 = 1 << 20;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    agent_mode: Option<String>,
    tool_permission: Option<String>,
    model_provider: Option<String>,
    use_g1_credits: Option<bool>,
}

fn check_settings(text: &[u8]) -> Result<()> {
    // serde_json의 오류에 파일 값이 들어갈 수 있어 줄·칸만 돌려준다.
    let settings: Settings = serde_json::from_slice(text)
        .map_err(|e| anyhow::anyhow!("agy settings.json 형식이 다르다({}줄 {}칸)", e.line(), e.column()))?;
    ensure!(settings.agent_mode.as_deref().is_none_or(str::is_empty), "agy 실행 모드를 기본으로 정한다");
    ensure!(
        matches!(settings.tool_permission.as_deref(), Some("request-review" | "strict") | None),
        "agy 도구 권한을 request-review 또는 strict로 정한다"
    );
    ensure!(settings.use_g1_credits != Some(true), "agy Use AI Credits를 끈 뒤 시작한다");
    ensure!(
        settings.model_provider.as_deref().is_none_or(str::is_empty),
        "agy에서 개인 Google 구독 provider를 고른 뒤 시작한다"
    );
    Ok(())
}

pub fn check_local_settings(home: &Path) -> Result<()> {
    let path = home.join(".gemini/antigravity-cli/settings.json");
    ensure!(
        std::fs::metadata(&path).context("agy settings.json을 찾지 못했다")?.is_file(),
        "agy settings.json이 일반 파일이 아니다"
    );
    let file = File::open(path).context("agy settings.json을 열지 못했다. 실행 머신의 OS 사용자 설정을 확인한다")?;
    ensure!(file.metadata()?.is_file(), "agy settings.json이 일반 파일이 아니다");
    let mut data = Vec::new();
    file.take(MAX_SETTINGS_BYTES + 1).read_to_end(&mut data).context("agy settings.json 읽기 실패")?;
    ensure!(data.len() as u64 <= MAX_SETTINGS_BYTES, "agy settings.json이 너무 크다");
    check_settings(&data)?;
    check_login_environment()
}

pub fn check_login_environment() -> Result<()> {
    for key in ["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GENAI_USE_VERTEXAI", "AGY_ADC_AUTH"] {
        ensure!(
            std::env::var_os(key).is_none_or(|v| v.is_empty()),
            "agy 개인 구독 실행 머신 환경에서 {key}를 해제한다"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_require_explicit_default_mode_and_refuse_permission_or_billing_overrides() {
        let ok = br#"{"agentMode":"","toolPermission":"request-review","useG1Credits":false}"#;
        assert!(check_settings(ok).is_ok());
        for (settings, reason) in [
            (r#"{"agentMode":"auto"}"#, "실행 모드"),
            (r#"{"agentMode":"","toolPermission":"always-proceed"}"#, "도구 권한"),
            (r#"{"agentMode":"","useG1Credits":true}"#, "Use AI Credits"),
            (r#"{"agentMode":"","modelProvider":"gemini"}"#, "개인 Google 구독"),
        ] {
            assert!(check_settings(settings.as_bytes()).unwrap_err().to_string().contains(reason));
        }
    }
}
