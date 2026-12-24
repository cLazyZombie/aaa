# herdr-web-ui에서 그대로 옮긴 파일

이 폴더의 `.ts` 파일은 [herdr-web-ui](https://github.com/devswha/herdr-web-ui) [고정 commit `aa624cb`](https://github.com/devswha/herdr-web-ui/tree/aa624cb56f550f9a7dd8bf4d59ed99ffc3921741)의 `src/lib/` 파일을 바꾸지 않고 옮긴 것이다(aaa는 참고 프로젝트 동작을 그대로 따른다).

| 파일 | 하는 일 |
| `composerImages.ts`·`composerImageMime.ts` | `compose.ts`의 imageMention·insertLeadingMention과 이미지 MIME 보완 원문. 대화 첨부를 초안에 온전히 넣는다(plan §8.219) |
|---|---|
| `terminalGlyphs.ts` | xterm DOM renderer가 칸보다 좁게 그린 글자(한글 등)를 키우고 칸 가운데 둔다. 조합 상자(`.composition-view`)의 글꼴 크기·자간·여백을 그 줄에 맞춘다(`fitView`). NFC, 아이콘 크기 |
| `terminalBoxGlyphs.ts` | 선·블록 문자를 글꼴 대신 칸 크기 상자로 그린다 |
| `viewport.ts` | 화면 키보드가 올라오면 보이는 높이(visualViewport)를 `--app-height`로 알리고 `data-keyboard`를 단다. `.app`이 그 높이가 되어 머리·터미널·입력 막대·키 막대가 키보드 위에 남는다. 페이지는 (0, 0)에 둔다 |
| `typography.ts` | 인터페이스 글자 크기의 한도(`UI_FONT_MIN` 11·`UI_FONT_MAX` 20), 저장값 거르기(`sanitizeUiFontSize`), `--ui-scale` 배율(`fontScale`). 설정 → 모양 「밀도」·「인터페이스 글자 크기」가 쓴다(차이 목록 T4) |
| `viewportResume.ts` | 다시 보일 때(visibilitychange·pageshow) 위를 다시 잰다 |
| `keyboard.ts` | `keyboardUp`, `keyboardHoldsGrid`(키보드는 화면 아래를 가릴 뿐이므로 높이만 줄면 PTY 크기를 바꾸지 않는다), `keyboardViewportReference` |
| `keys.ts` | 키 처리: `clipboardKey`(Ctrl+C·V를 자판 위치로도 읽는다), `modifyOtherKeysLevel`(`CSI > 4 ; n m` 추적), `ctrlEnterSequence`(modifyOtherKeys면 `CSI 27;5;13~`), 키 막대 유지 키(`StickyModifiers`, chord는 `terminalChord`·`keyFromData`·`physicalKey`) |
| `osc52.ts` | `parseOsc52`: pane 프로그램의 OSC 52 클립보드 쓰기(질의는 거절, 100 KiB 상한) |
| `keyBar.ts` | 키 막대 항목(기본 Esc·Tab·^C·Ctrl·Alt·Shift·Enter·↑↓←→), 저장값 거르기(`sanitizeKeyBarItems`), 키 이름 → bytes(`keyBarInputSequence`, DECCKM) |
| `KeyBarSettings.tsx`·`KeyBarSettings.css` | 설정 「키 바 편집」: 키 목록 순서·지우기, 키 추가, 고정 보조 키, 사용자 조합, 기본값으로 되돌리기(`src/components/KeyBarSettings.*`). CSS는 그대로, tsx는 i18n·useSettings 대신 한국어 문구·`settings.ts`(아이콘·단추 class는 참고 그대로) |
| `fontFamily.ts` | 설정 「터미널 글꼴」: 쉼표로 적은 글꼴 목록을 CSS 값으로 거르고(`sanitizeFontFamily`), 그 face를 받을 때까지 기다린다(`loadFontStack`). aaa는 `terminalFontStack` 대신 Meslotendard 목록 앞에 붙인다(plan §8.64) |
| `installedFonts.ts` | 「찾아보기」: 이 기기에 깔린 글꼴 목록(Chromium `queryLocalFonts`), 이름 거르기, 고정폭 판정(`isMonospaceFamily`) |
| `presence.ts` | 이 화면을 지금 쓰는지(보이고 focus가 있다): events WS로 host에 알린다. 쓰는 화면이 있으면 host는 Web Push를 보내지 않는다(`watchPageInUse`, plan §8.69) |
| `alertSound.ts`·`alertTurns.ts` | 알림 소리(질문은 오르는·완료는 내리는 두 음, 울리는 동안 온 완료는 겹치지 않음)와 탭 여럿 가운데 한 탭만 울리기(BroadcastChannel). plan §8.70 |
| `Droplet.css` | 앱 안 알림 모양(검은 카드가 내려와 펼쳐지고 접힘). plan §8.70 |
| `wakeLock.ts`·`visibility.ts` | 설정 「화면 켜짐 유지」: 보이는 동안만 screen wake lock을 걸고, 늦게 온 lock도 놓는다(`useScreenWakeLock`, `usePageVisible`) |
| `keyRepeat.ts` | 꾹 누르면 반복(`createKeyRepeat`: 400ms 뒤 50ms마다, 10px 넘게 밀면 취소) |
| `draft.ts` | 끊긴 동안 친 글(붙잡은 입력): 글·붙여넣기를 모으고 Enter·줄바꿈은 빼서 알리며, 1024자 상한, 저장 기록은 24시간(`restoreDraft`) |
| `terminalDraft.ts` | 입력줄 초안: 머신·pane마다 localStorage(32,768자 상한, 막히면 메모리). 보내는 동안 친 글은 두고 보낸 앞부분만 지운다 |
| `terminalWidths.ts` | 이모지·ZWJ 묶음·VS16·새 이모지를 herdr처럼 두 칸으로 센다(`matchHerdrWidths`, `@xterm/addon-unicode-graphemes` 위에 보정 셋, plan §8.53). session host vt100의 폭 표도 이것에서 만든다: 바꾸면 `node web/scripts/vt-widths.ts`로 다시 만든다(plan §8.167) |
| `wheelSteps.ts` | 한 손가락 끌기를 휠 걸음으로(`wheelSteps`·`finalStep`, plan §8.55) |
| `status.ts` | agent 상태 말·herdr TUI 글자(`indicatorGlyph`)·여러 pane 대표 상태(`rollupStatus`). `src/lib/status.ts`에서 `AgentStatus` import 한 줄만 그 타입 선언으로 바꿨다(plan §8.71) |
| `preferences.ts` | 화면들이 함께 쓰는 설정 이름(`SHARED_SETTING_KEYS`)·문서 형·한도. `src/lib/`가 아니라 `shared/preferences.ts`를 바꾸지 않고 옮겼다. host 쪽은 `crates/aaa-host/src/prefs.rs`가 Rust로 옮겼다(plan §8.79) |
| `sidebarPins.ts` | 목록 고정 열쇠(`machine:pane`)·순서·나누기 대상(이 기기 사본은 localStorage). 바꾸지 않았다(plan §8.79) |
| `conversationRefresh.ts` | 대화 다시 읽기 한 줄: push(`invalidate`)가 오면 바로 읽되 2초에 한 번까지, push가 되면 놓친 것을 10초마다(`BACKSTOP_MS`), 안 되면 2초마다(`setPushes`). 앞 쪽 읽기 `page()`도 사용한다(선택 cursor, plan §8.298). ES2022에 없는 Promise.withResolvers는 Promise 생성자로 바꾼다 |
| `touchReorder.ts` | 손가락으로 목록 줄 옮기기(길게 눌러 들어 끌어 놓기, 가장자리에서 목록이 굴러감): `src/lib/touchReorder.ts` 그대로. aaa pane 줄이 같은 class·`data-workspace`를 단다(plan §8.196) |
| `workspaceOrder.ts` | `placeBlock`(줄을 이웃 앞·뒤에 놓은 차례)만: `src/lib/workspaceOrder.ts`에서. herdr로 보내는 `workspaceMoves`는 없다(순서는 host 공유 설정 `paneOrder`, plan §8.196) |
| `tokens.css` | 디자인 token: 색(기본 amber, 밝음, charcoal·catppuccin 팔레트)·글자·크기·움직임·밀도. `src/styles.css` 18~494줄 그대로(plan §8.71) |
| `primitives.css` | 공용 조각 `visually-hidden`·`icon-button`·`btn`·`badge`. `src/styles.css` 549~561·981~1116·1149~1205줄 그대로 |
| `Sidebar.css`·`Machines.css` | 왼쪽 목록(머신 묶음·줄·상태 칸·바닥 줄). `src/components/` 것 그대로. aaa 마크업은 `web/src/Sidebar.tsx`. Agents 구역의 `AgentSidebar.css`는 에이전트 패널을 「작업」 트리로 합치며 뺐다(plan §8.280) |
| `phone.ts` | `src/lib/phone.ts`의 세 함수 그대로: `isLoopbackHost`, `deviceLabel`(pairing 기기 이름 「iPhone · Safari」), `takePairCode`(QR 주소의 `?pair=`를 읽고 바로 지움). plan §8.81 |
| `clipboard.ts` | `src/lib/clipboard.ts` 그대로: `copyText`(clipboard API가 없으면 copy 명령, 그래도 안 되면 고르기) |
| `QrCode.tsx`·`QrCode.css` | `src/components/QrCode.*` 그대로: QR을 inline SVG로(`qrcode-generator` 2.0.4, MIT). 설정 → 폰·기기 |
| `AccessGate.css`·`DevicesPanel.css`·`PhonePanel.css`·`ConfirmDialog.css` | `src/components/` 것 그대로. 마크업은 `web/src/AccessGate.tsx`·`DevicesPanel.tsx`·`PhonePanel.tsx`·`ConfirmDialog.tsx` |
| `modal.css` | `src/styles.css` 1269~1451줄 그대로: `.modal-scrim`·`.modal`·머리·몸·바닥, 휴대폰 sheet 움직임, 키보드가 있을 때, `.input`·`.select` |
| `useFocusTrap.ts`·`sheets.ts`·`sheetHistory.ts`·`useMediaQuery.ts` | 창 안에 Tab 가두기·여는 곳으로 focus 돌려주기, 휴대폰 sheet 아래로 밀어 닫기(`watchSheetExits`는 main.tsx), 시스템 「뒤로」로 닫기. `sheetHistory.ts`는 history 열쇠 이름만 `aaa:sheet`로 바꿨다 |
| `edgeSwipe.ts` | 768px 이하 목록 drawer를 손가락으로: 화면 안쪽에서 오른쪽으로 쓸면 열고, 열린 동안 왼쪽으로 쓸면 닫는다. 쓰는 동안 drawer가 손가락을 따라오고 놓은 자리·빠르기로 열림을 정한다. 대체로 세로인 쓸기·두 손가락·창(`aria-modal`) 위는 건드리지 않는다(`watchDrawerSwipe`). aaa는 왼쪽 끝 24px을 Safari·Android의 뒤로 쓸기에 둔다. 단순 누름·세로 스크롤은 메뉴를 유지하고, 오른쪽 쓸기가 확인될 때 열린 메뉴를 닫되 브라우저의 몸짓을 가로채지 않는다(t-1333). plan §8.146·§8.408 |
| `composerDraft.ts` | 대화 입력창 초안: pane마다 localStorage(막히면 메모리), 다른 탭 보내기 lease. `src/lib/composerDraft.ts` 그대로. aaa `ChatComposer`는 `read`·`set`만 쓴다(plan §8.166) |
| `UpdateNotice.css` | 「앱 다시 열기」 줄 모양. `src/components/UpdateControls.css` 1~51줄에서 `.update-notice` 규칙만(설정 화면 규칙은 뺐다). 마크업은 `web/src/UpdateNotice.tsx`(plan §8.166) |
| `SettingsControls.tsx`·`SettingsControls.css`·`SettingsDialog.css` | 설정 창의 묶음·줄·스위치·여럿 중 하나·한 칸씩(`src/components/SettingsControls.*` 그대로)과 창 배치(쪽 목록·쪽, 휴대폰은 목록 → 쪽, `src/components/SettingsDialog.css` 그대로). 마크업은 `web/src/SettingsDialog.tsx`. plan §8.97. §8.443에서 설정 창을 본문 전체로 바꾸고 실제 본문 폭에 따라 목록/내용을 나눈다. passkey와 긴 값의 줄 배치를 보완한다. §8.446에서 데스크톱 메뉴를 공통 왼쪽 패널로 옮기고 앱 drawer 폭을 휴대폰 전환 기준으로 쓴다 |
| `settingsHistory.ts` | 설정 창의 한 걸음(창·쪽·키 바 편집)마다 history 한 칸: 시스템 「뒤로」가 한 칸씩 나온다(`src/lib/settingsHistory.ts`, history 열쇠는 `aaa:`). §8.443에서 설정 query 주소·새 탭·새로고침 복원과 본문 이동을 더했다 |
| `terminalFileLinks.ts` | `isWebLink`: 웹 링크는 http(s)만 연다. `fileUriPath`는 보고 Markdown의 `file://` 링크를 파일 이름으로 읽을 때와 터미널 OSC 8 file URI에 쓴다. 터미널 글 속 파일 경로 링크(`terminalFileLinkProvider`)와 열 수 없는 OSC 8 링크 거르기(`hyperlinkFilter`)는 `web/src/Term.tsx`가 건다(plan §8.125) |
| `filePaths.ts` | 경로 조각(`pathParts`)·줄 참조 떼기(`fileLineTarget`, `a.ts:20:5`·`a.ts#L20`)·글 속 경로 찾기(`splitFilePaths`·`codeIsFilePath`): `src/lib/filePaths.ts` 그대로. 파일 보기가 쓴다(plan §8.125) |
| `useFileViewer.ts` | 파일 보기를 방문 기록 한 칸으로(시스템 「뒤로」·Escape·닫기가 같은 길, 열린 채로 다른 파일을 고르면 한 칸을 더하고 닫기는 모두 거둠, plan §8.575). `src/lib/useFileViewer.ts`에서 머신 ID 대신 pane만 두고(thread 결과물은 그 thread, 차이 목록 R1) history 열쇠 이름을 `aaa:`로 바꿨다 |
| `FileViewer.css` | 파일 보기 모양: `src/components/FileViewer.css` 그대로(줄 번호·색은 `HighlightedCode.css`). 마크업은 `web/src/FileViewer.tsx`(참고 `FileViewer.tsx`·`TextFileView.tsx`에서 옮긴 것, 남은 것은 plan §8.125) |
| `DirectoryBrowser.css`·`FileGlyph.tsx`·`fileIcons.ts`·`workspacePath.ts` | 파일 보기 안 폴더 보기: `src/components/DirectoryBrowser.css`(끝에 aaa 전역 `button` 규칙을 되돌리는 한 덩이)·`FileGlyph.tsx`(import 경로만), `src/lib/fileIcons.ts`·`workspacePath.ts` 그대로. 마크업은 `web/src/DirectoryBrowser.tsx`(읽기를 `pane_dir`로, 폴더 고르기·새 폴더는 뺌, plan §8.148) |
| `imageBox.ts` | Markdown 그림이 읽히기 전 자리(`imageSlotStyle`·`standaloneImage`): `src/lib/imageBox.ts` 그대로. 파일 보기 안 Markdown이 쓴다(plan §8.125) |
| `userMessageFold.ts` | 긴 사람 말을 접을지(`shouldFoldUserMessage`, 12줄·900자): `src/lib/userMessageFold.ts` 그대로. 대화 말 접기(plan §8.182) |
| `markdownImages.ts` | Markdown 그림의 경로를 문서 폴더 기준으로 읽고(`markdownImagePreview`) 20MiB를 넘으면 내려받기로: `src/lib/markdownImages.ts`에서 `FileInfo` import 경로만 `../gen/proto.ts`로 |
| `fileReader.ts` | 문서 폴더 기준 링크(`resolveFromDocument`)와 따로 여는 읽기 쪽 주소(`readerHref`, 아직 안 씀): `src/lib/fileReader.ts` 그대로 |
| `highlight.ts`·`highlight.worker.ts`·`offThread.ts`·`highlightOffThread.ts` | 문법 강조: 이름·fence 낱말로 문법 고르기(`languageForPath`·`languageForFence`), `@tanstack/highlight`(1.0.0, MIT, 참고와 같은 판)로 칠하기, 2KB 넘는 글은 worker가 한 번에 하나씩 2초 예산 안에(넘으면 worker를 끝냄), 칠한 결과 기억. `src/lib/` 것 그대로. `highlightOffThread.ts`만 `LinesCache` 생성자 매개변수 속성을 필드와 대입으로 풀었다(Node 형 지우기로 시험하려고). 시험은 `web/test/highlight.test.mjs`·`offThread.test.mjs`(← `src/lib/highlight.test.ts`·`offThread.test.ts`, plan §8.125) |
| `HighlightedCode.css` | 강조한 code 모양(줄 번호 CSS counter, 역할마다 색, 「너무 길어」 알림): `src/components/HighlightedCode.css` 그대로. 마크업은 `web/src/HighlightedCode.tsx` |
| `VirtualSource.tsx`·`VirtualSource.css`·`DiffWorkerPool.tsx` | 2,000줄 넘는 소스를 보이는 둘레의 줄만 그린다(`@pierre/diffs` 1.5.2 virtualizer, shadow root). 칠하기는 그 패키지의 worker 둘(Shiki JavaScript 엔진)이 하고, 줄 참조를 가운데로 데려오며 「긴 줄 바꿈」을 따른다. `src/components/` 것에서 import 경로만 바꿨다. 파일 보기가 따로 받는 조각으로 읽는다(plan §8.175) |
| `sourceTheme.ts`·`idleLease.ts` | 앱 token을 CSS 변수 theme로 shadow root에 넘기기(`SHADOW_CSS`), worker pool 설정, 빈 줄 복사 보존(`keepEmptyRows`), 마지막 보기가 닫힌 뒤 30초 남는 pool(`createIdleLease`). 그대로 |
| `sourcePreview.ts`·`filePreviewText.ts` | 소스를 어떻게 그리고 얼마나 읽는가: 가상화 문턱·칠하기 상한, 읽기 예산(Markdown·256KiB 이하 256KiB·5초, 큰 소스 8MiB·30초, 20만 줄), 보이는 글(`shownSource`), 줄 참조(`lineRequest`), 흘려 받는 읽기(`readFilePreviewText`). `sourcePreview.ts`만 옮기지 않은 `textPreview.ts`의 `hasPreview`를 안에 둔다. 시험은 `web/test/sourcePreview.test.mjs`·`filePreviewText.test.mjs`·`idleLease.test.mjs` |
| `markdown.ts`·`markdownHtml.ts` | 보고서 Markdown 파서(`parseMarkdown`: 제목·문단·목록·할 일·인용·code block·표·수식 원문, 굵게·기울임·지움·code·링크·파일 링크, `foldCode`). aaa는 HTML을 해석하지 않게(`html=false`) 부른다. 빈 alt 미디어를 읽고 빈 일반 링크는 원문을 보존하도록 스캐너를 보완했다(t-1351). 차이 목록 R1, plan §8.88 |
| `Markdown.css` | 그 모양: `src/components/ChatView.css`의 `.markdown` 규칙과 그림 자리·파일 단추 규칙(`.markdown-image`·`.image-slot`·`.markdown-file`)을 바꾸지 않고 골라 옮겼다(code 색·줄은 `HighlightedCode.css`)(수식·mermaid·skill·chat 말풍선 규칙은 뺐다). 맨 앞 `--chat-fs-body` 한 줄만 aaa가 둔다(참고는 `.chat-view`가 정한다) |
| `shortcutBindings.ts`·`shortcutRecorder.ts` | 앱 단축키 저장값(Mod+Shift 키 또는 정확한 조합)·거르기·브라우저/OS가 쥔 키, 설정에서 누른 조합 읽기(plan §8.94) |
| `terminalDispose.ts` | `disposeAfterPendingFrame`: xterm이 걸어 둔 frame과 그 뒤 task가 돈 다음에 터미널을 치운다(snapshot의 RIS 뒤 Viewport가 치운 renderer를 읽던 TypeError). 시험은 `web/test/terminalDispose.test.mjs`(← `src/lib/terminalDispose.test.ts`, bun:test → node:test만). aaa는 pane을 넘길 때마다 터미널을 내리므로 `Term.tsx`가 받은 출력을 xterm이 다 읽은 뒤에 부른다(plan §8.94 「읽기 전에 넘기기」) |
| `RowMenu.css`·`menu.css` | 목록 줄의 ⋯ 메뉴 모양: `src/components/RowMenu.css` 그대로, `menu.css`는 `src/styles.css` 1453~1520줄(`.menu`·`.menu-item`·`.menu-heading`) 그대로. 마크업은 `web/src/RowMenu.tsx`(plan §8.103) |
| `PaneRename.css` | pane 이름 창: `src/components/PaneCanvas.css`의 `.pane-rename-form` 그대로, 이름 글자를 칸 위에 두는 aaa 규칙 한 줄을 더함. 마크업은 `web/src/PaneRename.tsx`(plan §8.109) |
| `NewSessionDialog.css`·`recent-directories.ts` | 새 pane 창 모양과 머신마다 최근 폴더(`src/components/NewSessionDialog.css`·`src/lib/recent-directories.ts` 그대로). 마크업은 `web/src/NewSessionDialog.tsx`·`AgentPicker.tsx`·`RecentFolderChips.tsx`(plan §8.126) |
| `Composer.css`·`messageQueue.ts` | 대화 입력창 모양과 이 기기에 붙잡은 메시지 저장(`src/components/Composer.css`·`src/lib/messageQueue.ts` 그대로, 저장 열쇠 머리 `herdr-web-ui:queue:`도 그대로). 마크업은 `web/src/ChatComposer.tsx`(plan §8.130) |
| `PromptCard.css` | 화면 선택 창 카드 모양(`src/components/PromptCard.css` 그대로). 마크업은 `web/src/PromptCard.tsx`(← `src/components/PromptCard.tsx`의 그리기, 문구는 i18n.ko.ts, 입력창으로 답하기·계획 파일·omo 단계는 뺌), 읽기와 답 키는 host `crates/aaa-host/src/prompt.rs`(← `server/prompt.ts`의 Claude·Codex 읽기와 `answerKeys`, plan §8.172) |
| `CommandPalette.css` | 명령 팔레트 모양(`src/components/CommandPalette.css` 그대로). 마크업은 `web/src/CommandPalette.tsx`, 검색·묶음은 `web/src/palette.ts`(plan §8.132) |

agent 표시 `AgentMark`(plan §8.49·§8.56): `AgentMark.tsx`·`AgentMark.css`·`agentMark.ts`는 `src/components/AgentMark.tsx`·`src/components/AgentMark.css`·`src/lib/agentMark.ts`를 그대로 옮겼다(`AgentMark.tsx`는 import 경로만). `agentSvgMarks.ts`는 `src/components/agentSvgMarks.ts`에서 droid(Factory favicon)·maki(maki.sh favicon) 두 줄만 뺐다. 참고가 그 출처의 사용 허락을 적지 않아서다. 그 agent는 머리글자 표시(FallbackMark)로 보인다. 참고는 Claude·Codex·Cursor·OpenCode·omp·gjc·omo 표시를 같은 저자의 chatmux llm-logo-provider 묶음에서 옮겼다고 적는다. `agentSvgMarks.ts`의 나머지는 LobeHub Icons(`@lobehub/icons-static-svg`, 아래 MIT)다. `AgentMark.tsx`의 Claude 표시는 참고의 타일 대신 LobeHub Icons `claude-color`(1.95.1 `icons/claude-color.svg` 경로 그대로, 같은 MIT 고지)로 바꿨다(plan §8.255). **Claude 로고는 Anthropic, Codex(OpenAI) 로고는 OpenAI의 상표이며, 그 밖의 표시도 각 소유자의 것이다.** aaa는 pane에서 도는 agent를 가리키는 데만 쓰며 그들과의 관계를 뜻하지 않는다.

그대로 복사하지 못하고 옮긴 파일(import·문구만 바꿈, 고지는 같다): `web/src/herdr/droplet.ts`(← `src/lib/droplet.ts`, 알림 대상을 주소 hash 하나로, pane 상태 판정 함수는 N3에서), `web/src/herdr/Droplet.tsx`(← `src/components/Droplet.tsx`, 아이콘·문구·머리 재기만), `web/src/push.ts`(← `src/lib/push.ts`, aaa API), `web/src/PushTestControls.tsx`(← `src/components/PushTestControls.tsx`, 문구), `web/src/alerts.ts`(← `src/App.tsx` 알림 부분·`src/lib/notifications.ts`), `web/src/herdr/install.ts`(← `src/lib/install.ts`, `t("…")`를 참고 `i18n.ko.ts`의 한국어로, 설정 「폰 및 기기 → 설치」 줄(사이드바 바닥 단추는 §8.248에서 없앴다), plan §8.68), `web/src/herdr/pinchFontSize.ts`(← `src/lib/pinchFontSize.ts`, settings import 경로만), `web/src/herdr/shortcuts.ts`(← `src/lib/shortcuts.ts`, settings·actions import와 `useShortcuts`가 읽는 저장값만, plan §8.94), `web/src/usage.ts`(← `src/lib/usage.ts`), `web/src/UsageMeters.tsx`(← `src/components/UsageMeters.tsx`), `web/src/TerminalInput.tsx`, `web/src/KeyBar.tsx`, `web/src/SettingsDialog.tsx`(← `SettingsDialog.tsx`·`SettingsControls.tsx` 일부). `web/src/preferences.ts`·`web/src/preferencesSync.ts`(← `src/lib/preferencesSync.ts`, 순수 규칙과 hook을 나눔, 설정 store 자리만 aaa 것, plan §8.79), `web/test/preferences.test.mjs`(← `src/lib/preferencesSync.test.ts`). `web/src/Markdown.tsx`(← `src/components/Markdown.tsx`, 렌더만: KaTeX·mermaid는 aaa에 아직 없어 참고의 대체 모양(원문)으로, 그림·파일 열기는 파일 보기 안에서만(밖에서는 대체 글·이름 뒤 경로), 문구는 참고 `i18n.ko.ts`, plan §8.88·§8.125), `web/src/FilePathLink.tsx`(← `src/components/FilePathLink.tsx`, 문구만), `web/src/HighlightedCode.tsx`(← `src/components/HighlightedCode.tsx`, import 경로와 문구만), `web/src/formatBytes.ts`(← `src/lib/bridgeProgress.ts`의 `formatBytes` 한 함수). `web/src/RowMenu.tsx`(← `src/components/RowMenu.tsx`, import 경로와 「취소」 문구, 닫지 않는 항목 `stay`·sheet 단추 글 `closeLabel`(t-1946), plan §8.103). `web/src/PaneRename.tsx`(← `src/components/PaneCanvas.tsx` `PaneRename`, 문구는 aaa 말(「패널」 대신 pane)·한도 상수, plan §8.109). `web/src/NewSessionDialog.tsx`(← `src/components/NewSessionDialog.tsx`, 문구는 참고 i18n.ko.ts, workspace 자리는 pane, 탭 모드·폴더 찾아보기·주소 초안을 뺌)·`web/src/AgentPicker.tsx`(← `src/components/AgentPicker.tsx`, 고를 줄은 머신 profile)·`web/src/RecentFolderChips.tsx`(← `src/components/RecentFolderChips.tsx`, 문구만), plan §8.126. `web/src/paneLens.ts`(← `src/lib/paneLens.ts`와 settings.ts `forgetPaneViews`·App.tsx `storedView`, 열쇠 머리 `aaa:view:`, plan §8.128)·`web/src/ChatComposer.tsx`(← `src/components/Composer.tsx` 글 칸·보내기·빠른 답과 PaneTerminal.tsx `composer-queue`, 문구는 i18n.ko.ts, plan §8.130). `web/src/CommandPalette.tsx`(← `src/components/CommandPalette.tsx`, 문구는 i18n.ko.ts, aaa에 없는 동작·폴더·plugin을 뺌)·`web/src/palette.ts`(← `src/lib/paletteSearch.ts`·`machinePalette.ts`·`paletteSettings.ts`, workspace 자리는 머신 안 프로젝트와 pane 묶음)·`web/test/palette.test.mjs`(← 그 시험들), plan §8.132. `web/public/sw.js`의 캐시 부분(← `public/sw.js` 1~190줄, 경로를 aaa 파일(아이콘·`/fonts/`·`/v/`)로, 셸을 갖기 전 끊긴 처음 실행에만 aaa `offline.html`, 주석은 한국어로), `web/scripts/service-worker-build.ts`(← `scripts/service-worker-build.ts` 그대로), `web/test/service-worker-build.test.mjs`(← `scripts/service-worker-build.test.ts`의 사례를 node:test로, plan §8.115). host `crates/aaa-host/src/usage.rs`는 `server/usage.ts`를 Rust로 옮긴 것이다(plan §8.45).

아이콘은 참고처럼 `lucide-react`(1.47.0, ISC, 참고 bun.lock과 같은 판)를 쓴다.

aaa에서 쓰는 곳: `web/src/Term.tsx`(`adjustTerminalGlyphs`, `matchHerdrWidths`, `wheelSteps`, `keyboardHoldsGrid`·`keyboardUp`, 키 처리·OSC 52·웹 링크·유지 키, 앱 단축키를 터미널에서 거르기 `isAppShortcut`), `web/src/App.tsx`(`useShortcuts`), `web/src/SettingsDialog.tsx`(단축키 설정: `shortcutBindings.ts`·`shortcutRecorder.ts`), `web/src/KeyBar.tsx`(참고 `KeyBar.tsx`를 옮김), `web/src/TerminalInput.tsx`(참고 `TerminalInput.tsx`를 옮김, `terminalDraft.ts`), `web/src/main.tsx`(`viewport.ts`), `web/src/api.ts`(`presence.ts`: events WS `presence`). 조합 상자의 색은 herdr-web-ui가 정하지 않아(xterm.css 검은 배경 그대로) aaa가 `web/src/compositionView.ts`에서 그 칸 색과 실제 커서 줄 자리에 맞춘다(사용자 지시·보고, plan §8.37).

```
MIT License

Copyright (c) 2026 devswha

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

LobeHub Icons(`agentSvgMarks.ts`, `AgentMark.tsx`의 Claude):

```
MIT License

Copyright (c) 2023 LobeHub

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```


## t-1075 조합 표시 책임 이동

`terminalGlyphs.ts`의 줄 글꼴·상자 보정은 유지한다. 조합 상자의 `fitView` 계산은
`../compositionView.ts`로 이동했고 그 MutationObserver는 제거했다. 미리보기와 textarea의
위치·높이·색·글꼴을 같은 adapter가 적용해 서로 덮어쓰지 않게 한다. 이 부분은 위의
“바꾸지 않고 옮긴 파일”에서 예외다. 이동한 계산의 MIT 고지를 유지한다.
## 터미널 폭의 Unicode 속성 갱신

`terminalWidths.ts`는 Unicode 17.0의 `Mc`, `Emoji_Presentation`, `Default_Ignorable_Code_Point`를
`terminalWidthProperties.ts`의 범위로 읽는다. 웹과 Rust 폭 표 생성기가 같은 범위를 쓴다.

1. 목표 Unicode 버전으로 `web/scripts/vt-width-properties.mjs`의 `unicodeVersion`을 바꾼다.
2. 그 버전의 Unicode가 포함된 Node에서 `node web/scripts/vt-width-properties.mjs`를 실행한다.
3. `node web/scripts/vt-widths.ts`로 Rust 표와 시험 사례를 다시 만들고 변경을 확인한다.
4. `node --test web/test/vtWidths.test.mjs`로 저장한 출력이 웹 폭 규칙과 일치하는지 확인한다.
