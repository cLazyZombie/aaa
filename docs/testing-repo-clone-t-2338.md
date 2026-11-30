# 새 저장소 자동 복제 검증

- `cargo test --profile verify --locked -p aaa --test m13 repo_clone::`은 실제 host와 두 agent를 띄운다. 로컬 Git 원격은 OS가 고른 포트에서만 듣는다. 시험은 연결 전 대기, 원본 등록 철회, 복제·메타데이터 보존, 지정 머신에서 실제 할 일 시작, 대상 폴더 충돌, 같은 origin의 기존 checkout 재사용, 수동 등록 해제와 디스크 파일 보존을 본다. 각 복제 단계는 host의 흐름 사건으로 기다린다.
- `cargo test --profile verify --locked -p aaa-agent --lib repo_clone::`은 허용한 Git origin 형식과 주소에 들어간 자격 증명 거부, 복제 도중 생긴 빈 대상 폴더 보존을 확인한다.
- `aaa-host`의 `spread_`와 `workspace_access::` 시험은 새 저장소의 자동 배정이 기본 꺼짐이고, 기획 자동화는 승인한 머신·저장소 범위에서 시작하는 것을 확인한다.
