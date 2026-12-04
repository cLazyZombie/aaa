# thread 임시 디스크와 종료 정리

## 개발 확인

- `m13::thread_temp`는 실제 host·agent·pane 경로로 두 thread를 띄운다. pane이 받은 임시 경로를 네 환경 변수와 대조해 작은 프레임을 쓰고 보고한다. 사본이 완전한 thread의 전용 폴더를 지우고 사본 일부가 빠진 thread와 아직 열린 thread 자료를 보존하는지 확인한다.
- host 단위 시험은 열린 상태, 재회수할 새 보고, 부분 사본, 건너뛴 사본과 이전 머신에 대한 정리 요청의 조건을 확인한다.
- agent 단위 시험은 시스템 디스크 거부와 별도 작업 디스크 확인, 예전 Claude 기록의 소유·성공·출력 경로 제약을 확인한다. Windows 실기에서는 열린 파일을 보존하고 닫힌 확인 파일의 handle만 삭제하는 동작도 본다.
- macOS에서 APFS 볼륨의 물리 저장 장치를 대조했다. 작업 루트가 시스템 볼륨에 있는 머신은 현재 작업 루트를 쓰고, 별도 작업 볼륨이 있는 머신은 그 볼륨을 쓴다.
- 긴 경로의 macOS Claude sandbox Bash가 시스템 임시 폴더로 돌아가는 분기를 설치된 Claude에서 확인했다. 별도 디스크가 있을 때는 짧은 전용 경로를 확인하고, FFmpeg·프로파일러에는 `AAA_THREAD_TMP`를 출력 경로로 직접 넘긴다. [Claude Code 환경 변수](https://code.claude.com/docs/en/env-vars)
- Windows는 시스템 드라이브와 작업 위치의 물리 디스크 번호를 비교한다. 드라이브 문자가 다른 파티션은 같은 디스크일 수 있다. [Windows 볼륨의 디스크 위치](https://learn.microsoft.com/windows/win32/api/winioctl/ni-winioctl-ioctl_volume_get_volume_disk_extents)

운영 파일 삭제와 운영 harness 대화 재실행은 개발 검증에서 제외했다. Windows 실기 검증은 시험 전용 폴더를 사용하고 서비스·예약 작업·Run 키·사용자 PATH·방화벽 목록을 전후 대조했다.
