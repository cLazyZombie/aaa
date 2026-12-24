# Windows에서 자식 프로세스에 넘기는 경로 표기 검증 (t-3421)

Windows의 `std::fs::canonicalize`는 `\\?\C:\…` 꼴을 내고 드라이브 글자를 대문자로 바꾼다. 이 꼴이 밖으로 나가
두 가지가 깨졌다: Claude thread가 시작·재개마다 신뢰 창을 띄웠고, thread의 `TEMP`를 읽는 도구가 실패했다.

## Claude가 신뢰를 찾는 키

Windows 11 실기에서 격리한 `CLAUDE_CONFIG_DIR`와 가짜 토큰으로 Claude 2.1.355를 띄워 쟀다.

| 띄운 cwd | 미리 적은 키 | 신뢰 창 |
| --- | --- | --- |
| `C:\work\plain` | `C:/work/plain` | 안 뜸 |
| `C:\work\plain` | `c:/work/plain` | 뜸 |
| `C:\work\plain` | `C:\work\plain` | 뜸 |
| `C:\work\plain` | `\\?\C:\work\plain`(고치기 전) | 뜸 |
| `c:\work\plain` | `C:/work/plain` | 뜸 |
| `c:\work\plain` | `c:/work/plain` | 안 뜸 |
| `\\?\C:\work\plain` | `C:/work/plain` | 안 뜸 |
| 저장소의 worktree·하위 폴더 | 그 폴더 하나 | 안 뜸 |

- 드라이브 글자까지 글자 그대로 견준다. 작업 루트를 `c:\…`로 등록한 머신은 접두만 벗겨서는 고쳐지지 않는다.
- 사람이 수락하면 Claude는 드라이브 대·소문자 두 키를 적는다. 저장소 안에서는 본 저장소 루트를 적는다. aaa는 그 넓은 키를
  쓰지 않고 thread의 작업 폴더 하나만 적는다.
- junction을 거친 cwd는 Claude가 실제 위치로 풀고, 그 밖의 폴더 이름 대소문자는 띄운 그대로 둔다.

## 임시 폴더

고치기 전 판의 thread 안에서 `cmd`의 `cd /d %TEMP%`는 UNC 경로라며 거부됐고, `git worktree add`는 `%TEMP%` 아래에
폴더를 만들지 못했다(`Invalid argument`). 간단한 Git Bash `mktemp`와 rustc 링크는 그 꼴에서도 됐다.

## `canonicalize` 결과가 가는 곳

| 자리 | 가는 곳 | 처리 |
| --- | --- | --- |
| `aaa-session` `account.rs` claude | `.claude.json`의 `projects` 키 | 고침: 띄운 cwd의 표기 |
| `aaa-session` `account.rs` codex | `config.toml` 신뢰·hook 키 | 이미 `dunce` |
| `aaa-agent` `thread_temp.rs` | `TEMP`·`TMP`·`TMPDIR`·`CLAUDE_CODE_TMPDIR`·`AAA_THREAD_TMP` | 고침: 환경에 넣을 때만 줄임 |
| `thread_temp/artifacts.rs` | `git worktree add`·`CARGO_TARGET_DIR` | 위 환경에서 나와 함께 고쳐짐(`\\?\` 인자는 Git이 거부했다) |
| `thread_temp/artifacts.rs` 회수 | `git worktree remove`·Git의 cwd | 둠: 두 꼴 모두 되는 것을 확인. 작업 세션의 `aaa artifact`도 지울 때는 실제 경로를 쓴다 |
| `repo_clone.rs` | Git의 cwd, project.toml에 적히는 저장소 경로 | 고침 |
| `review/workspace.rs` | 검수 실행기·Git의 cwd, `HOME`·`TEMP`, `GIT_ALTERNATE_OBJECT_DIRECTORIES` | 고침 |
| `Slot.root`·`RootInfo.real_path`, sweep, `remove_*` | 기록·대조·삭제 | 둠: 저장된 값과 글자 그대로 견주고, `nul` 같은 이름은 접두가 있어야 지운다 |
| `files.rs`·`page.rs` | 웹의 파일 보기 | 둠: 받은 경로를 다시 `canonicalize`해 같은지 본다. 화면에는 접두가 보인다 |
| `dispatch.rs` `resolved_spawn_cwd` | agy 신뢰 창의 경로와 대조 | 둠: 띄운 cwd와 먼저 견준다. 자동 수락 범위를 바꾸지 않는다 |
| `install/detect.rs`(`aaa install`) | `agent.toml`의 `work_root`와 따로 정하지 않은 `default_cwd`. 세션·thread의 cwd·`AAA_THREAD_WORK_DIR`·`git worktree add` 인자로 나간다 | 둠(남은 것): 같은 실제 root를 다른 표기로 등록하면 거부하므로 설정값만 바꾸면 재설치가 막힌다. `aaa setup`은 사람이 적은 표기를 쓴다 |
| `install/engine/supervisor*`(`aaa install`) | 서비스의 `HOME`·`AAA_CONFIG_DIR`·`AAA_STATE_DIR`, 거기서 나오는 `CLAUDE_CONFIG_DIR`·`CODEX_HOME` | 둠(남은 것): 승인한 계획·pipe 이름과 얽혀 있다. `aaa setup` 서비스는 이 길을 쓰지 않는다 |
| `chat.rs`·`harness_cache.rs`·`preparation.rs`·`deploy`·`ipc.rs` | 안에서 대조 | 둠: 양쪽이 같은 꼴이거나 별칭을 따로 다룬다 |
| `aaa-host` `image_rpc.rs`·`image_agy.rs`·`orch/projects.rs` `repo_arg` | host가 Windows일 때 이미지 실행기의 홈·project.toml의 host 저장소 경로 | 둠(남은 것): 이미지 결과 검사가 같은 꼴에 묶여 있고, Windows host는 rollout 대상이 아니라 실기로 확인하지 못했다 |
| 그 밖의 `aaa-host` | host 안의 저장·대조 | 둠 |

작업 루트가 네트워크 경로(UNC)이면 `dunce`가 줄이지 않아 접두가 남는다. 그런 루트는 이번에 다루지 않았다.

## 시험

- `account::tests::claude_key_keeps_launch_spelling_with_forward_slashes`: 표기 바꾸기(모든 OS).
- `account::tests::claude_windows_key_follows_the_launch_drive_case_and_resolves_only_links`: 드라이브 대소문자·접두·junction(Windows).
- `account::tests::isolated_claude_preserves_preferences_and_replaces_only_trust`: 키가 하나뿐이다. macOS 키는 그대로다.
- `thread_temp::thread_temp_reuses_recorded_slots_and_hands_children_a_plain_path`: 고치기 전 기록의 칸을 다시 쓰고,
  환경에는 접두가 없고, sweep이 주인 없음으로 보지 않으며, 정리가 이웃 칸을 지우지 않는다(macOS·Windows).
- `thread_temp::artifacts::windows_worktree_made_with_a_plain_path_is_reclaimed_by_its_real_path`: 보통 꼴로 만든 검증 checkout을
  실제 경로로 회수하고, 접두가 없으면 지워지지 않는 `nul` 파일도 정리한다(Windows).
  agent 쪽 회수와 목록에 나가는 경로를 본다. `aaa artifact` 명령이 환경값을 실제 경로로 바꾸는 부분은 시험하지 않는다.

저장소 복제와 검수 작업 폴더의 표기는 따로 시험하지 않는다.

## Windows 실기

Windows 11에서 기존 설치와 떨어진 host·agent를 한 실험실 폴더에 띄웠다. 작업 루트는 소문자 드라이브(`c:\…`)로 등록하고,
계정에는 가짜 토큰을 넣어 실제 Claude 2.1.355를 aaa의 기동 경로로 시작했다. 재시작은 agent와 session host를 끝낸 뒤
agent를 다시 띄우고 `thread restart --resume`으로 했다.

| 본 것 | 고치기 전 `b50a4dff` | 고친 뒤 |
| --- | --- | --- |
| 새 thread(일반 폴더·저장소 worktree) | 둘 다 신뢰 창 | 둘 다 바로 입력창 |
| 재시작한 thread(일반 폴더·저장소 worktree) | 둘 다 신뢰 창 | 둘 다 바로 입력창 |
| aaa가 적은 신뢰 키 | `\\?\C:\…` | `c:/…/<thread 작업 폴더>` 하나 |
| `TEMP`·`TMP`·`TMPDIR`·`CLAUDE_CODE_TMPDIR`·`AAA_THREAD_TMP` | `\\?\C:\…` | `C:\…` |
| `cd /d %TEMP%`, `git worktree add %TEMP%\wt` | 둘 다 실패 | 둘 다 됨 |
| Git Bash `mktemp`·`$TMPDIR` 쓰기, rustc 링크·실행 | 됨 | 됨 |

저장소 worktree에서는 Claude가 본 저장소 루트 키도 스스로 만들지만 `hasTrustDialogAccepted`는 `false`다.
가짜 토큰이라 모델의 답은 받지 못했다. pnpm은 그 머신에 Node가 없어 실행하지 않았다.
Windows에서 `aaa-session`의 `account::`·`user_files`와 `aaa-agent`의 `thread_temp`·`work_root`·`repo_clone`·`review`·`threads::`
단위 시험을 실행했다.
