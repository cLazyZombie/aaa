# 보고 판 하드링크·판 수 상한·디스크 여유 시험(t-2923)

보고를 고칠 때마다 첨부 전체를 새 r 판에 복사해 host 디스크가 찬 사건의 수리 검증이다. 설계는 [plan §8.568](plan.md#8568-보고-판-하드링크판-수-상한디스크-여유12-14-t-2923).

## 유닛·통합 시험

| 시험 | 확인하는 것 |
| --- | --- |
| `aaa-common` `file_space::tests::hard_links_share_one_key_and_byte_compare_reads_whole_file` | 하드링크는 같은 식별, 마지막 바이트만 달라도 다름, 원본이 짧으면 다름 |
| `library_store::tests::new_versions_link_unchanged_files_and_usage_and_prune_count_shared_bytes_once` | 바뀌지 않은 파일은 앞 판과 inode 공유, 바뀐 파일·최신 이름은 따로. 사용량은 나눈 파일을 한 번만 셈. 옛 판 후보 크기는 실제로 풀리는 1바이트 |
| `library_store::tests::compact_links_old_duplicate_versions_without_changing_bytes_and_dry_run_writes_nothing` | 미리 보기는 쓰지 않음, 압축 뒤 내용 그대로·임시 이름 없음, 다시 돌리면 이미 공유로 셈 |
| `library_store::tests::restore_brings_moved_versions_back_linked_and_leaves_the_source_untouched` | 원장에 없는 판·이미 있는 판·크기가 다른 판은 까닭과 함께 건너뜀, 가까운 판과 링크, 원본 폴더 보존, 실패 판의 임시 폴더 없음 |
| `library_store::tests::low_space_warns_once_per_drop_and_stop_line_refuses_new_copies` | 경고선 아래 한 번 알림, 정지선 아래 publish·판 보존 거부(번호 예약 전), 회복 뒤 다시 내려가면 다시 알림 |
| `library_store::tests::active_thread_keeps_newest_and_referenced_versions_even_past_the_size_limit` | 진행 중 thread의 최신 N판·답한 질문·살아 있는 링크·열린 할 일 링크의 판 보존, 폐기한 링크의 판은 정리, 보호분 초과여도 「판 수」로 정리·경고, 0이면 모두 보존 |
| `library_store::tests::repeated_path_in_one_version_never_rewrites_the_inode_shared_with_older_versions` | 한 판 안에 같은 이름이 두 번 와도(대소문자만 다른 경로 등) 앞 판과 나눈 inode를 제자리에서 자르지 않음 |
| `orch::report_tests::low_disk_stop_line_lets_unchanged_last_collect_resolve_and_holds_question_reports` | 정지선 아래라도 바뀐 것 없는 마지막 회수는 성공, 첨부가 바뀌면 판 보존 실패, 질문 카드가 있는 보고는 본문까지 보류 |
| `orch::report_tests::low_disk_stop_line_updates_only_the_body_and_retries_the_copy_after_space_returns` | 정지선 아래 thread 회수는 본문만 갱신하고 사본 「실패」, 여유가 돌아오면 같은 보고로 판 생성 |
| `library_links::tests::retention_protected_overflow_only_notifies_once` | 보호분만으로 상한을 넘으면 보호 밖 사본을 지우고 경고는 한 번(예전 단언은 「아무것도 안 지움」이었다) |

하드링크 대조 후보를 0개로 바꾸면 첫 시험이 실패하는 것을 확인했다. 같은 이름 재기록 전 이름 떼기와 정지선의 「바뀐 것 없음」 판정을 빼면
두 새 시험이 실패하는 것도 확인했다.

시험 빌드의 host는 디스크 여유를 기준 위(u64 최대값)로 두고 시작한다. 실행 머신의 실제 여유가 경고선·정지선 아래여도 관련 없는 시험이 흔들리지 않는다.
