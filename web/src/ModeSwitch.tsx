// 꾸민 모습과 원문을 바꾸는 두 칸 단추(plan §8.575): 앱 안 파일 보기와 앱 밖 문서 페이지가 함께 쓴다
import "./MarkdownFile.css";

export function ModeSwitch({ raw, rich = "꾸밈", onRaw }: { raw: boolean; rich?: string; onRaw: (raw: boolean) => void }) {
  return (
    <div className="mode-switch" role="group" aria-label="보는 방식">
      <button type="button" aria-pressed={!raw} onClick={() => onRaw(false)}>{rich}</button>
      <button type="button" aria-pressed={raw} onClick={() => onRaw(true)}>원문</button>
    </div>
  );
}
