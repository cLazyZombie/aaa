# 파일 화면과 n2 색 검증(t-3706)

동작은 [usage.md 「파일 화면」](usage.md#파일-화면)에 있다.

| 무엇 | 시험 |
| --- | --- |
| 디스크 폴더: 무시된 이름·`.git` 감추기, 비밀 파일 표시, 숫자순, 이름 찾기 | `aaa-agent` `browse::tests::disk_folder_hides_ignored_names_and_git_and_marks_secrets` |
| 비밀 파일은 이름만, `..`·절대 경로·`.git`·허용 폴더 밖 거절 | `browse::tests::disk_open_shuts_secrets_and_refuses_paths_outside` |
| 링크는 가리키는 곳으로 판정(main과 디스크 모두). 밖 폴더 링크 아래는 있는지도 알리지 않음 | `browse::tests::links_are_judged_by_what_they_point_at` |
| main은 커밋된 파일만, 다른 branch의 판과 비밀 파일은 조각 읽기도 거절 | `browse::tests::main_shows_committed_files_and_reads_only_that_branch` |
| 원래 있던 파일 보기의 비밀 파일 거절 | `aaa-agent` `files::tests::secret_files_are_not_opened` |
| 저장소의 아래 폴더인지 알리기, git이 아닌 폴더의 찾기가 상한에서 멈추면 알리기 | `browse::tests::folder_inside_a_repository_tells_where_it_is`·`folder_without_git_is_listed_and_searched` |
| HTML 페이지에 비밀 이름의 파일을 넣지 않음 | `aaa-agent` `page::tests::puts_the_folders_own_files_into_the_page` |
| 보기 권한 기기는 요청 넷 모두 거절 | `aaa-proto` `control_classification`, 웹 E2E 164 |
| 주소·줄 번호·넘길 글·번호 표지 줄 | `web/test/filePlace.test.mjs` |
| n2 문법: 시험 칸·표시·글·숫자·주석·타입, 이름으로 쓴 문맥 낱말, 끼운 식, 닫히지 않은 글 | `web/test/n2Highlight.test.mjs` |
| 짧은 글의 강조기와 긴 파일·diff의 강조기가 글자마다 같은 종류 | 같은 파일의 마지막 시험 |
| 실제 host·agent·git에서 트리·문서·thread·줄·diff·찾기, 짧은 n2와 2,000줄 넘는 n2의 색(Chromium·WebKit), 비밀 파일, 보기 권한, 휴대폰, 저장소의 아래 폴더에서 일하는 thread | 웹 E2E `164-files` |
| origin이 움직여도 main의 트리와 본문이 같은 판, 문서의 링크·그림, 한 조각을 넘는 파일, 보기 권한 기기의 옛 주소 | 웹 E2E `139-doc-ids` |
| 옛 `k-NNNN`·`#design=`·`n-NNNN`·`#idea=` 넘기기, 옮긴 문서의 옛 번호 | 웹 E2E `139-doc-ids`·`137-idea-links` |
| `aaa plan`에는 `preview`·`check`만 있음, thread brief의 기획 문서 절 | m13 `design_branch` |

예제 `web/test/fixtures/n2-sample.n2`는 시험용으로 새로 지었다. 문맥 낱말은 이름으로도 쓰이므로 문법 자리에서만 칠한다. 두 강조기의 대조 시험은
한쪽만 고치면 실패한다.

파일 4,149개와 3,531개인 저장소에서 잰 값(같은 머신, 요청마다 다섯 번): main의 폴더 38~59ms, 이름 찾기 33~41ms, 파일 열기 38~73ms.
디스크의 폴더 8~12ms, 이름 찾기 16~28ms, 파일 열기 1~3ms. 화면은 자리를 고른 뒤 31~185ms, 찾는 글자를 친 뒤 184~196ms에 나왔다.
origin이 같은 디스크에 있던 값이라, 실제 origin을 받는 때(맨 위, 1분에 한 번)는 그 시간이 더 든다.

지운 기획 화면의 시험(웹 E2E 135·136·138·140, `designModel`·`designLoad`)은 함께 지웠다. 옛 검증 기록 문서는 그때의 기록으로 남긴다.
