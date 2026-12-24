# Windows에서 자식 프로세스에 넘기는 경로 표기 검증 (t-3421)

Windows의 `std::fs::canonicalize`는 `\\?\C:\…` 꼴을 내고 드라이브 글자를 대문자로 바꾼다. 이 꼴이 밖으로 나가
두 가지가 깨졌다: Claude thread가 시작·재개마다 신뢰 창을 띄웠고, thread의 `TEMP`를 읽는 Git Bash·링커·pnpm이 실패했다.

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

## `canonicalize` 결과가 가는 곳

| 자리 | 가는 곳 | 처리 |
| --- | --- | --- |
| `aaa-session` `account.rs` claude | `.claude.json`의 `projects` 키 | 고침: 띄운 cwd의 표기 |
| `aaa-session` `account.rs` codex | `config.toml` 신뢰·hook 키 | 이미 `dunce` |
| `aaa-agent` `thread_temp.rs` | `TEMP`·`TMP`·`TMPDIR`·`CLAUDE_CODE_TMPDIR`·`AAA_THREAD_TMP` | 고침: 환경에 넣을 때만 줄임 |
| `thread_temp/artifacts.rs` | `git worktree add`·`CARGO_TARGET_DIR` | 위 환경에서 나와 함께 고쳐짐(`\\?\` 인자는 Git이 거부했다) |
| `thread_temp/artifacts.rs` 회수 | `git worktree remove`·Git의 cwd | 둠: 두 꼴 모두 되는 것을 확인 |
| `repo_clone.rs` | Git의 cwd, project.toml에 적히는 저장소 경로 | 고침 |
| `review/workspace.rs` | 검수 실행기·Git의 cwd, `HOME`·`TEMP`, `GIT_ALTERNATE_OBJECT_DIRECTORIES` | 고침 |
| `Slot.root`·`RootInfo.real_path`, sweep, `remove_*` | 기록·대조·삭제 | 둠: 저장된 값과 글자 그대로 견주고, `nul` 같은 이름은 접두가 있어야 지운다 |
| `files.rs`·`page.rs` | 웹의 파일 보기 | 둠: 받은 경로를 다시 `canonicalize`해 같은지 본다. 화면에는 접두가 보인다 |
| `dispatch.rs` `resolved_spawn_cwd` | agy 신뢰 창의 경로와 대조 | 둠: 띄운 cwd와 먼저 견준다. 자동 수락 범위를 바꾸지 않는다 |
| `install/detect.rs` | 설치 계획·`agent.toml`의 `work_root` | 둠: 같은 실제 root를 다른 표기로 등록하면 거부하므로 재설치가 막힌다. `aaa setup`은 적은 표기를 쓴다 |
| `chat.rs`·`harness_cache.rs`·`preparation.rs`·`deploy`·`ipc.rs`·install 감독 | 안에서 대조 | 둠: 양쪽이 같은 꼴이거나 별칭을 따로 다룬다 |
| `aaa-host` `image_rpc.rs`·`image_agy.rs`·`orch/projects.rs` `repo_arg` | host가 Windows일 때 이미지 실행기의 홈·project.toml의 host 저장소 경로 | 둠(남은 것): 이미지 결과 검사가 같은 꼴에 묶여 있고, Windows host는 rollout 대상이 아니라 실기로 확인하지 못했다 |
| 그 밖의 `aaa-host` | host 안의 저장·대조 | 둠 |

## 시험

- `account::tests::claude_key_keeps_launch_spelling_with_forward_slashes`: 표기 바꾸기(모든 OS).
- `account::tests::claude_windows_key_follows_the_launch_drive_case_and_resolves_only_links`: 드라이브 대소문자·접두·junction(Windows).
- `account::tests::isolated_claude_preserves_preferences_and_replaces_only_trust`: 키가 하나뿐이다. macOS 키는 그대로다.
- `thread_temp::thread_temp_reuses_recorded_slots_and_hands_children_a_plain_path`: 고치기 전 기록의 칸을 다시 쓰고,
  환경에는 접두가 없고, sweep이 주인 없음으로 보지 않으며, 정리가 이웃 칸을 지우지 않는다(macOS·Windows).
