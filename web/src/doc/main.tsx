// 앱 밖에서 연 md(공유 주소·새 탭·웹 보고서 안 링크)를 꾸며 보이는 페이지(plan §8.575). host(web/doc_page.rs)가 글을 자료로 넣어 보낸다.
// 남이 쓴 글이 온다: 앱과 같은 파서라 HTML은 글자로 남고, http(s)·mailto가 아닌 주소는 링크가 되지 않으며, CSP는 host가 넣은 script
// 하나만 허용한다. cookie·저장소·앱 API가 없는 opaque origin이다.
import { useCallback, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { ArrowLeft, Download } from "lucide-react";
import "../herdr/tokens.css";
import "../herdr/primitives.css";
import "../herdr/modal.css";
import "../github-themes.css";
import "../herdr/FileViewer.css";
import "../MarkdownFile.css";
import "./page.css";
import { CodeLines, useHighlightedLines } from "../HighlightedCode.tsx";
import { Markdown, MarkdownAnchorContext, MarkdownAttachmentContext, MarkdownImageContext, OpenDocContext, OpenLinkContext } from "../Markdown.tsx";
import { ModeSwitch } from "../ModeSwitch.tsx";
import { formatBytes } from "../formatBytes.ts";
import { isMarkdownPath, scrollToHeading, siblingPath } from "../markdownDoc.ts";

/** `path`: 보고서 폴더 안 경로. `folder`가 거짓이면(파일 하나만 읽는 주소) 옆 파일의 그림·링크를 열지 않는다 */
type Doc = { path: string; text: string; size: number; shown: number; folder: boolean };

/** 이 문서의 주소에서 보고서 폴더의 주소 */
const folderUrl = (path: string): string => {
  const depth = path.split("/").length;
  return location.pathname.split("/").slice(0, -depth).join("/") + "/";
};

function Page({ doc }: { doc: Doc }) {
  const [raw, setRaw] = useState(false);
  const body = useRef<HTMLDivElement>(null);
  const code = useHighlightedLines(raw ? doc.text.replace(/^\uFEFF/, "") : "", "markdown");
  const file = useCallback((src: string): string | null => {
    const at = doc.folder ? siblingPath(doc.path, src) : null;
    return at === null ? null : folderUrl(doc.path) + at.split("/").map(encodeURIComponent).join("/");
  }, [doc]);
  const image = useCallback(async (src: string) => { const url = file(src); return url === null ? null : ({ kind: "inline", url } as const); }, [file]);
  // 다른 md는 같은 탭에서 이어 읽는다. 그 밖의 파일은 새 탭이다
  const openDoc = useCallback((href: string) => { if (!isMarkdownPath(href)) return false; location.assign(href); return true; }, []);
  // 앱 안에서만 뜻이 있는 주소(`aaa:`·`#report=`)는 여기서 갈 곳이 없다
  const openLink = useCallback((href: string) => !/^(?:https?:\/\/|mailto:)/i.test(href), []);
  const toAnchor = useCallback((hash: string) => scrollToHeading(body.current, hash), []);
  useEffect(() => { if (location.hash.length > 1) toAnchor(location.hash.slice(1)); }, [toAnchor]);
  const name = doc.path.split("/").pop()!;
  // 기기 cookie로 읽는 주소는 origin 없는 이 페이지에서 다시 부르면 401이다: 받은 글(host가 온전한 UTF-8 전체만 준다)을 그대로 저장한다
  const save = () => {
    const url = URL.createObjectURL(new Blob([doc.text], { type: "text/markdown" }));
    Object.assign(document.createElement("a"), { href: url, download: name }).click();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  };
  const text = doc.text.replace(/^\uFEFF/, "");
  const cut = doc.shown < doc.size;
  return (
    <div className="file-reader doc-page">
      <header className="modal-header file-reader-header">
        {/* 웹 보고서의 iframe 안에는 브라우저 단추가 없다 */}
        {window.parent !== window && <button type="button" className="icon-button file-viewer-action" aria-label="돌아가기" title="돌아가기" onClick={() => history.back()}><ArrowLeft aria-hidden="true" /></button>}
        <div className="file-viewer-title">
          <h1 className="modal-title" title={doc.path}><span className="file-viewer-stem">{name}</span></h1>
          {cut && <p className="doc-page-cut" role="status">전체 {formatBytes(doc.size)} 중 처음 {formatBytes(doc.shown)}만 보입니다. <a href="?raw=1">원문 전체 보기</a></p>}
        </div>
        <ModeSwitch raw={raw} onRaw={setRaw} />
        {doc.folder
          ? <a className="icon-button file-viewer-action" href="?download=1" download={name} aria-label="내려받기" title="내려받기"><Download aria-hidden="true" /></a>
          : <button type="button" className="icon-button file-viewer-action" aria-label="내려받기" title="내려받기" onClick={save}><Download aria-hidden="true" /></button>}
      </header>
      <div className="file-viewer-body file-reader-body" ref={body}>
        <div className="file-viewer-content">
          {raw ? <CodeLines className="file-viewer-text" lines={code.lines} open={null} lineNumbers wrap /> : (
            <MarkdownAttachmentContext.Provider value={file}><MarkdownImageContext.Provider value={image}><OpenDocContext.Provider value={openDoc}>
              <OpenLinkContext.Provider value={openLink}><MarkdownAnchorContext.Provider value={toAnchor}>
                <Markdown className="file-viewer-markdown file-viewer-markdown-readable">{text}</Markdown>
              </MarkdownAnchorContext.Provider></OpenLinkContext.Provider>
            </OpenDocContext.Provider></MarkdownImageContext.Provider></MarkdownAttachmentContext.Provider>
          )}
        </div>
      </div>
    </div>
  );
}

// 앱 설정(테마)은 이 origin에서 읽을 수 없다: 기기의 밝기를 따른다
const light = matchMedia("(prefers-color-scheme: light)");
const paint = (): void => { Object.assign(document.documentElement.dataset, { theme: light.matches ? "light" : "dark", palette: light.matches ? "github-light" : "github-dark-dimmed" }); };
light.addEventListener("change", paint);
paint();
createRoot(document.getElementById("root")!).render(<Page doc={JSON.parse(document.getElementById("doc")!.textContent!) as Doc} />);
