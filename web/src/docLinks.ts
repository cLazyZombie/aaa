// 옛 기획서 번호(`k-NNNN`, t-1957)와 옛 아이디어 번호(`n-NNNN`, t-1959)가 가리키는 문서. 파일 화면의 그 문서로 잇는다
import { useEffect, useState } from "react";
import { call } from "./api";

function useTable(up: boolean, read: () => Promise<[string, string][]>): Map<string, string> | null {
  const [table, setTable] = useState<Map<string, string> | null>(null);
  useEffect(() => {
    if (!up) return;
    let live = true;
    // 못 읽으면 빈 표다: 번호는 글자로 보인다
    read().then((rows) => { if (live) setTable(new Map(rows)); }, () => { if (live) setTable((old) => old ?? new Map()); });
    return () => { live = false; };
  }, [up, read]);
  return table;
}

const readIds = () => call({ op: "design_ids" }).then((r) => (r.kind === "design_ids" ? r.ids.map((i): [string, string] => [i.id, `${i.repo}/${i.path}`]) : []));
const readIdeas = () => call({ op: "idea_links" }).then((r) => (r.kind === "idea_links" ? Object.entries(r.links).flatMap(([id, doc]): [string, string][] => (doc ? [[id, doc]] : [])) : []));

/** 번호 → `<저장소>/<경로>`. 아직 읽지 못했으면 null */
export const useDesignIds = (up: boolean) => useTable(up, readIds);
export const useIdeaLinks = (up: boolean) => useTable(up, readIdeas);
