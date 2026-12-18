import type { ArtifactStatus } from "./gen/proto";
import { formatBytes } from "./formatBytes";

const when = (ms: number) => new Date(ms).toLocaleString("ko-KR");

function sizeLabel(bytes: number | null) {
  if (bytes == null) return "크기 미확인";
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  return formatBytes(bytes);
}

export function ThreadArtifacts({ items }: { items: ArtifactStatus[] }) {
  return (
    <section className="card files thread-artifacts" data-testid="thread-artifacts">
      <h2>남은 산출물</h2>
      <ul>
        {items.map((item, index) => (
          <li key={index}>
            <div>
              <strong>{item.name}</strong>
              <div className="muted">{item.reason}</div>
            </div>
            <span className="muted">
              <span>{sizeLabel(item.bytes)}</span>
              {item.attempted_at_ms != null && <> · 정리 시도 {when(item.attempted_at_ms)}</>}
              {item.expires_at_ms != null && <> · 삭제 예정 {when(item.expires_at_ms)}</>}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}
