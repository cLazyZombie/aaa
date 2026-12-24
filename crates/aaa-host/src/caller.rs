//! front 연결을 연 프로세스가 어느 aaa pane 안에서 돌았나(plan §8.164). env(`AAA_SESSION_ID`) 자기 신고 대신 host가 판정한다.
//!
//! - 연결한 프로세스 pid(front socket peer credential, [`aaa_common::ipc::LocalListener::accept_peer`])에서, host 머신(로컬
//!   agent) pane child가 그 프로세스이거나 조상에 있으면 그 pane 안이다. 변수를 지우거나(`env -u`) 다른 셸로 띄우거나
//!   `setsid`로 터미널을 버려도 조상이 남는다.
//! - 조상이 끊겼으면(`nohup … &`로 부모가 끝나 init에 붙었다) 세션 leader를 본다. pane child는 PTY 세션의 leader이고(portable-pty
//!   `setsid`), Claude Code Bash 도구의 셸은 따로 세션을 열지만 pane 안 agent의 자식이다. leader가 살아 있고 pane 안이면 그 pane이다.
//! - 떼어 낸 프로세스는 어디서 왔는지 모르니 보기만 준다(unix): 세션 leader가 끝났거나(double fork), 터미널 없이 스스로 세션
//!   leader이거나(`setsid -f`), 터미널 없는 세션의 leader가 init의 자식이다. host·로컬 agent와 같은 세션(시험·CI가 띄운 CLI,
//!   agent가 띄운 routine 명령)은 뺀다.
//! - pid를 못 읽으면 닫힌 쪽(보기만)이다.
//! - 참고: herdr·herdr-projects는 `HERDR_PANE_ID` env를 그대로 믿고, herdr는 peer pid를 로그에만 쓴다(`local_stream_peer_description`).
//!   pane 범위를 host가 정하는 선례는 t3code의 thread 범위 token(fail-closed, `McpSessionRegistry.ts`)이다.
//! - 남는 한계: 같은 사용자 권한이라 OS 경계는 아니다(pane 밖 데몬에 띄워 달라고 하면 — 새 터미널을 여는 tmux·ssh 등 — 사람의
//!   터미널과 가를 수 없다). Linux에서 init 대신 subreaper(systemd --user)에 붙으면 「leader가 init의 자식」을 놓친다. Windows는
//!   세션·제어 터미널이 없어 조상만 본다. 원격 머신 pane은 그 머신에 front socket이 없어 해당이 없다.

use aaa_common::process;

/// pid를 모르는 pane 경고는 host마다 한 번
static NO_PID_WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) use aaa_common::caller::Caller;
use aaa_common::caller::judge;

impl crate::Host {
    pub(crate) fn caller_of(&self, pid: Option<u32>) -> Caller {
        // 끝났거나 못 읽는 프로세스: 닫힌 쪽
        let Some(pid) = pid.filter(|p| process::parent(*p).is_some()) else { return Caller::Detached };
        let (panes, agents) = {
            let i = self.inner.lock().unwrap();
            let running: Vec<_> = i
                .panes
                .iter()
                .filter(|(_, p)| p.info.state.is_running() && i.machines.get(&p.machine_id).is_some_and(|m| m.local))
                .collect();
            // pid가 없는 pane은 판정에서 빠진다(그 안의 CLI가 사람처럼 보인다): 운영자가 알게 한 번 남긴다
            if let Some((id, _)) = running.iter().find(|(_, p)| p.info.pid.is_none())
                && !NO_PID_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed)
            {
                tracing::warn!(pane = %id, "pid를 모르는 pane이 있어 그 안의 CLI를 thread 범위로 가리지 못한다(plan §8.164)");
            }
            let panes: Vec<(String, u32)> =
                running.iter().filter_map(|(id, p)| p.info.pid.map(|c| ((*id).clone(), c))).collect();
            let agents: Vec<u32> =
                i.machines.values().filter(|m| m.local && m.conn.is_some()).filter_map(|m| m.agent_pid).collect();
            (panes, agents)
        };
        let mut trusted: Vec<u32> =
            agents.into_iter().chain([std::process::id()]).filter_map(process::session).collect();
        trusted.dedup();
        judge(pid, &panes, &trusted)
    }

    /// 음성 API를 부른 프로세스가 aaa 밖인가. CLI 판정([`judge`])보다 좁다: 음성은 사용자 말로 전해지므로 모르면 거절한다.
    /// - host·agent와 그 자손(자동화 명령)은 CLI에서는 밖이지만 여기서는 aaa다.
    /// - host와 agent를 OS 감독자가 따로 띄웠으면(launchd·systemd) 그 작업 묶음도 본다: 부모를 끊고 달아난 자동화·thread의
    ///   프로세스에 묶음이 남는다. 한 터미널에서 띄운 개발 실행은 묶음이 같아 가를 수 없으므로 앞의 판정만 쓴다.
    pub(crate) fn voice_caller(&self, holders: &[u32], browser: bool) -> Result<(), &'static str> {
        let me = std::process::id();
        let (panes, agents) = {
            let i = self.inner.lock().unwrap();
            let panes: Vec<(String, Option<u32>)> = i
                .panes
                .iter()
                .filter(|(_, p)| p.info.state.is_running() && i.machines.get(&p.machine_id).is_some_and(|m| m.local))
                .map(|(id, p)| (id.clone(), p.info.pid))
                .collect();
            let agents: Option<Vec<u32>> =
                i.machines.values().filter(|m| m.local && m.conn.is_some()).map(|m| m.agent_pid).collect();
            (panes, agents.unwrap_or_default())
        };
        if agents.is_empty() {
            return Err("이 Mac의 agent를 아직 확인하지 못했다");
        }
        let Some(panes) = panes.into_iter().map(|(id, pid)| Some((id, pid?))).collect::<Option<Vec<_>>>() else {
            return Err("프로세스를 모르는 pane이 있어 부른 쪽을 가를 수 없다");
        };
        let own: Vec<u32> = agents.iter().copied().chain([me]).collect();
        let mut jobs = supervised_jobs(me, &agents, &panes)?;
        if !jobs.is_empty() {
            jobs = self.remember_jobs(jobs)?;
        }
        // 묶음을 적은 뒤에 본다: 휴대폰에서 켤 때도 지금 도는 pane의 묶음이 남는다
        if holders.is_empty() {
            return Err("부른 프로세스를 찾지 못했다");
        }
        for pid in holders {
            outside(*pid, &panes, &own, &jobs, browser)?;
        }
        Ok(())
    }

    /// 로컬 agent 프로세스를 적어 둔다(로컬 socket peer credential)
    pub(crate) fn note_agent_pid(&self, machine_id: &str, pid: Option<u32>) {
        if let Some(m) = self.inner.lock().unwrap().machines.get_mut(machine_id) {
            m.agent_pid = pid;
        }
        // 이 agent가 끝난 뒤에도 그 묶음에 남은 프로세스를 가린다
        if let Some(jobs) = pid.and_then(|pid| supervised_jobs(std::process::id(), &[pid], &[]).ok())
            && !jobs.is_empty()
        {
            aaa_common::diagnostic::ignored(self.remember_jobs(jobs), "음성 요청을 받을 때 다시 적는다");
        }
    }

    /// 이 부팅에서 본 aaa 작업 묶음에 더하고 모두 돌려준다. agent를 갱신하면 묶음이 바뀌지만 앞 묶음에서 달아난 프로세스는 남는다
    pub(crate) fn remember_jobs(&self, now: Vec<String>) -> Result<Vec<String>, &'static str> {
        const KEY: &str = "voice_jobs";
        let broken = |error: String| {
            tracing::warn!(error, "aaa 작업 묶음 기록 실패");
            "aaa 작업 묶음을 확인하지 못했다"
        };
        let boot = aaa_common::util::boot_id();
        let _one = self.voice_jobs.lock().unwrap();
        let old = self.db.meta(KEY).map_err(|e| broken(e.to_string()))?;
        let seen: Vec<String> = old
            .and_then(|text| serde_json::from_str::<(String, Vec<String>)>(&text).ok())
            .filter(|(at, _)| *at == boot)
            .map_or_else(Vec::new, |(_, jobs)| jobs);
        let mut jobs = seen.clone();
        jobs.extend(now);
        jobs.sort();
        jobs.dedup();
        if jobs != seen {
            let text = serde_json::to_string(&(boot, &jobs)).map_err(|e| broken(e.to_string()))?;
            self.db.set_meta(KEY, &text).map_err(|e| broken(e.to_string()))?;
        }
        Ok(jobs)
    }
}

/// aaa 작업 묶음. host와 agent의 묶음이 같으면(한 터미널에서 띄운 개발 실행) 비고, 하나라도 읽지 못하면 오류다
fn supervised_jobs(host: u32, agents: &[u32], panes: &[(String, u32)]) -> Result<Vec<String>, &'static str> {
    let job = aaa_common::tcp_peer::job;
    const UNKNOWN: &str = "aaa 작업 묶음을 확인하지 못했다";
    let read: Option<Vec<String>> = agents.iter().copied().map(job).collect();
    let (Some(mine), Some(mut jobs)) = (job(host), read) else { return Err(UNKNOWN) };
    if jobs.contains(&mine) {
        return Ok(Vec::new());
    }
    // agent를 갱신해도 session host는 앞 agent의 묶음에 남는다
    let left: Option<Vec<String>> = panes.iter().map(|(_, pid)| job(*pid)).collect();
    jobs.extend(left.ok_or(UNKNOWN)?);
    jobs.push(mine);
    Ok(jobs)
}

/// `browser`: 음성을 켜는 화면의 연결. Safari는 launchd가 따로 띄운 세션 머리(WebKit Networking)가 연결을 열어 떼어 낸 프로세스와
/// 같아 보인다. 그 실행 파일이고 작업 묶음이 aaa와 다르다고 확인될 때만 받는다
fn outside(pid: u32, panes: &[(String, u32)], own: &[u32], jobs: &[String], browser: bool) -> Result<(), &'static str> {
    const INSIDE: &str = "aaa가 띄운 프로세스에서는 부를 수 없다";
    #[cfg(unix)]
    if process::uid(pid).is_none() || process::uid(pid) != process::uid(std::process::id()) {
        return Err("다른 사용자의 프로세스다");
    }
    match judge(pid, panes, &[]) {
        Caller::Pane(_) => return Err(INSIDE),
        Caller::Detached if !from_app(pid) && !(browser && !jobs.is_empty() && webkit(pid)) => return Err(INSIDE),
        _ => {}
    }
    if own.contains(&pid) || process::ancestors(pid).iter().any(|p| own.contains(p)) {
        return Err(INSIDE);
    }
    if !jobs.is_empty() && aaa_common::tcp_peer::job(pid).is_none_or(|job| jobs.contains(&job)) {
        return Err(INSIDE);
    }
    Ok(())
}

/// macOS가 가진 WebKit의 연결 프로세스인가: 시스템 폴더 아래의 그 자리이고 파일 주인이 root다. 사용자 권한으로는 꾸밀 수 없다
#[cfg(target_os = "macos")]
fn webkit(pid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    process::image(pid)
        .is_some_and(|image| webkit_image(&image) && std::fs::metadata(&image).is_ok_and(|file| file.uid() == 0))
}

#[cfg(not(target_os = "macos"))]
fn webkit(_: u32) -> bool {
    false
}

/// 커널은 `/System/Library`가 아니라 cryptex의 긴 경로로 알려 주므로 앞과 끝만 본다
#[cfg(any(target_os = "macos", all(test, unix)))]
fn webkit_image(image: &std::path::Path) -> bool {
    image.starts_with("/System")
        && image.ends_with(
            "System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.Networking.xpc/\
             Contents/MacOS/com.apple.WebKit.Networking",
        )
}

/// launchd가 띄운 앱의 살아 있는 자손인가. Codex는 명령을 새 세션으로 띄워 떼어 낸 프로세스와 같아 보이지만 조상이 앱까지
/// 이어진다. 달아난 프로세스는 줄기 끝이 자기(자기가 만든 세션)다
fn from_app(pid: u32) -> bool {
    let top = process::ancestors(pid).into_iter().take_while(|p| *p != 1).last();
    top.is_some_and(|top| process::parent(top) == Some(1) && process::session(top) == Some(1))
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    use super::*;

    /// 떼어 낸 프로세스(터미널 없는 세션 leader, init의 자식)는 보기만, host·로컬 agent 세션이면(routine 명령) 밖이다.
    /// pane child의 자손은 그 pane이다.
    #[test]
    fn detached_trusted_and_pane() {
        // 중간 프로세스가 끝나 init에 붙은 뒤 새 세션을 열고, pid를 알린 뒤 표준 입력이 닫힐 때까지 기다린다
        let script = "use POSIX (); my $k = fork // die; if ($k) { waitpid($k, 0); exit 0 } \
                      my $kp = $$; my $x = fork // die; exit 0 if $x; \
                      select(undef, undef, undef, 0.005) while getppid() == $kp; \
                      POSIX::setsid() or die; $| = 1; print \"$$\\n\"; 1 while sysread(STDIN, my $b, 1);";
        let mut top =
            Command::new("perl").args(["-e", script]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(top.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let x: u32 = line.trim().parse().unwrap();
        assert_eq!(process::parent(x), Some(1));
        assert_eq!(judge(x, &[], &[]), Caller::Detached);
        assert_eq!(judge(x, &[], &[x]), Caller::Outside, "host·agent 세션");
        assert_eq!(judge(x, &[("p".into(), 1)], &[]), Caller::Pane("p".into()), "조상에 pane child");
        drop(top.stdin.take());
        top.wait().unwrap();
        // 시험 프로세스의 자식: 같은 세션이 host 세션이면 밖이다
        let me = std::process::id();
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let sid = process::session(me).unwrap();
        assert_eq!(judge(child.id(), &[], &[sid]), Caller::Outside);
        assert_eq!(judge(child.id(), &[("q".into(), me)], &[]), Caller::Pane("q".into()));
        child.kill().unwrap();
        child.wait().unwrap();
    }

    /// 음성: CLI에서는 밖인 host·agent 자손(자동화)과 aaa 작업 묶음에 남은 프로세스도 거절한다
    #[test]
    fn voice_refuses_automation_panes_and_leftover_jobs() {
        let me = std::process::id();
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        let sid = process::session(pid).unwrap();
        let plain = judge(pid, &[], &[]);
        assert_eq!(judge(pid, &[], &[sid]), Caller::Outside, "CLI는 자동화 명령을 밖으로 본다");
        assert!(outside(pid, &[], &[me], &[], false).is_err(), "agent의 자손");
        assert!(outside(pid, &[], &[pid], &[], false).is_err(), "agent 자신");
        assert!(outside(pid, &[("p".into(), me)], &[], &[], false).is_err(), "pane의 자손");
        if plain == Caller::Outside {
            assert_eq!(outside(pid, &[], &[], &[], false), Ok(()));
            assert_eq!(outside(pid, &[], &[], &["다른 묶음".into()], false), Ok(()));
        }
        // Codex처럼 앱이 새 세션으로 띄운 명령: 앱까지 이어질 때만 밖이다
        use std::os::unix::process::CommandExt;
        let mut leader = Command::new("sleep");
        // SAFETY: fork 뒤 async-signal-safe한 setsid만 부른다
        unsafe {
            leader.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
        }
        let mut leader = leader.arg("30").spawn().unwrap();
        assert_eq!(judge(leader.id(), &[], &[]), Caller::Detached);
        assert_eq!(outside(leader.id(), &[], &[], &[], false).is_ok(), from_app(leader.id()));
        assert!(outside(leader.id(), &[], &[me], &[], false).is_err(), "자동화가 새 세션으로 띄운 것");
        // 부모가 끝나 launchd에 붙은 세션 머리: Safari의 연결 프로세스와 꼴이 같아도 실행 파일이 다르면 켜지도 못한다
        let mut top = Command::new("sh");
        top.args(["-c", "echo $$; exec sleep 30 >/dev/null 2>&1"]).stdin(Stdio::null()).stdout(Stdio::piped());
        // SAFETY: fork 뒤 async-signal-safe한 fork·_exit·setsid만 부른다. 부모는 바로 끝나고 자식이 새 세션으로 남는다
        unsafe {
            top.pre_exec(|| match libc::fork() {
                0 if libc::setsid() >= 0 => Ok(()),
                n if n > 0 => libc::_exit(0),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
        let mut top = top.spawn().unwrap();
        let mut line = String::new();
        BufReader::new(top.stdout.take().unwrap()).read_line(&mut line).unwrap();
        top.wait().unwrap();
        let orphan: u32 = line.trim().parse().unwrap();
        assert_eq!(judge(orphan, &[], &[]), Caller::Detached);
        let job = aaa_common::tcp_peer::job(orphan).unwrap();
        assert!(outside(orphan, &[], &[], &["다른 묶음".into()], false).is_err(), "말은 받지 않는다");
        assert!(outside(orphan, &[], &[], &["다른 묶음".into()], true).is_err(), "기억하지 못한 묶음에서 달아난 것");
        let networking = "System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/\
                          com.apple.WebKit.Networking.xpc/Contents/MacOS/com.apple.WebKit.Networking";
        for (root, want) in [("/System/Cryptexes/OS/", true), ("/", true), ("/tmp/", false)] {
            assert_eq!(webkit_image(std::path::Path::new(&format!("{root}{networking}"))), want, "{root}");
        }
        assert!(!webkit_image(std::path::Path::new("/System/tmp/com.apple.WebKit.Networking")));
        assert!(outside(orphan, &[], &[], &[job], true).is_err(), "aaa 묶음에서 달아난 것");
        assert!(outside(orphan, &[], &[], &[], true).is_err(), "묶음을 모르는 개발 실행");
        // SAFETY: 위에서 띄운 sleep의 pid다
        unsafe { libc::kill(orphan as i32, libc::SIGKILL) };
        leader.kill().unwrap();
        leader.wait().unwrap();
        if let Some(job) = aaa_common::tcp_peer::job(pid) {
            assert!(outside(pid, &[], &[], &[job], false).is_err(), "aaa 묶음에 남은 프로세스");
        }
        assert_eq!(supervised_jobs(me, &[pid], &[]), Ok(vec![]), "묶음이 같은 개발 실행은 묶음으로 가르지 않는다");
        assert!(supervised_jobs(me, &[u32::MAX - 1], &[]).is_err(), "묶음을 모르는 agent");
        // 묶음이 다른 프로세스(launchd·init)를 agent로 두면 pane의 묶음까지 읽는다
        if aaa_common::tcp_peer::job(1).is_some_and(|job| Some(job) != aaa_common::tcp_peer::job(me)) {
            assert!(supervised_jobs(me, &[1], &[("p".into(), pid)]).is_ok());
            assert!(supervised_jobs(me, &[1], &[("p".into(), u32::MAX - 1)]).is_err(), "묶음을 모르는 pane");
        }
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
