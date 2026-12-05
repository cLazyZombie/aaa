//! host 터미널에서 고른 머신의 공식 agy OAuth를 진행한다.

use std::process::ExitCode;

use aaa_common::front::FrontClient;
use aaa_proto::{AgyLoginAction as Action, AgyLoginState as State, FrontRequest, FrontResponse, SecretText};
use anyhow::{Result, bail, ensure};

pub(crate) fn run(machine: String, json: bool) -> Result<ExitCode> {
    crate::person::require("`aaa account agy-login`")?;
    ensure!(!json, "agy 로그인은 대화형 터미널에서 진행한다");
    aaa_common::resource::disable_core_dump("agy login");
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(async {
        let mut client = FrontClient::connect(&aaa_config::paths::state_dir()).await?;
        ensure!(client.proto.minor >= 200, "agy 로그인에는 Front API 1.200 이상 host가 필요하다. aaa를 갱신한다");
        tokio::select! {
            result = authenticate(&mut client, machine) => result,
            signal = tokio::signal::ctrl_c() => {
                signal?;
                bail!("agy 로그인을 취소했다");
            },
        }
    })
}

async fn authenticate(client: &mut FrontClient, machine: String) -> Result<ExitCode> {
    let mut next = call(client, Some(machine), Action::Start).await?;
    loop {
        let action = match next {
            State::Starting | State::Finishing => Action::Status,
            State::Authorize { url } => {
                eprintln!("브라우저에서 아래 주소를 열어 이 머신에 등록한 Google 계정으로 로그인한다.\n{}", url.0);
                let code = match inquire::Password::new("Google 일회용 코드")
                    .with_display_mode(inquire::PasswordDisplayMode::Hidden)
                    .without_confirmation()
                    .prompt()
                {
                    Ok(code) => code,
                    Err(inquire::InquireError::OperationCanceled | inquire::InquireError::OperationInterrupted) => {
                        let state = call(client, None, Action::Cancel).await?;
                        if matches!(state, State::Cancelled) {
                            bail!("agy 로그인을 취소했다");
                        }
                        bail!("agy 로그인 취소를 요청했다");
                    }
                    Err(e) => return Err(e.into()),
                };
                Action::Submit { code: SecretText(code.trim().into()) }
            }
            State::SignedIn => {
                println!("선택한 머신의 agy 로그인을 확인했다.");
                return Ok(ExitCode::SUCCESS);
            }
            State::Cancelled => bail!("agy 로그인을 취소했다"),
            State::Failed { error } => bail!("{error}"),
        };
        next = call(client, None, action).await?;
    }
}

async fn call(client: &mut FrontClient, machine: Option<String>, action: Action) -> Result<State> {
    match client.call(FrontRequest::AgyLogin { machine, action }).await?? {
        FrontResponse::AgyLogin { login } => Ok(login),
        _ => bail!("host가 예상하지 못한 agy 로그인 응답을 보냈다"),
    }
}
