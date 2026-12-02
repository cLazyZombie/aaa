// 한 번 푼 입력은 같은 브라우저의 해당 aaa 세션에서 계속 쓴다.
// 머신과 pane ID는 이름 변경·새로고침 뒤에도 같고 새 세션에는 새 ID가 생긴다.
import { useEffect, useState } from "react";
import { logIgnoredFailure } from "./errorDiagnostic";

const unsaved = new Set<string>();

function isUnlocked(key: string): boolean {
  if (unsaved.has(key)) return true;
  try {
    return localStorage.getItem(key) === "1";
  } catch (error) {
    logIgnoredFailure(error, "스레드 대화 잠금 읽기");
    return false;
  }
}

// TermView는 머신·pane별로 마운트된다.
export function useThreadChatUnlock(owner: string) {
  const key = `aaa:chat-unlocked:${owner}`;
  const [unlocked, setUnlocked] = useState(() => isUnlocked(key));
  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (event.key === key || event.key === null) setUnlocked(isUnlocked(key));
    };
    window.addEventListener("storage", sync);
    setUnlocked(isUnlocked(key));
    return () => window.removeEventListener("storage", sync);
  }, [key]);

  function unlock() {
    try {
      localStorage.setItem(key, "1");
    } catch (error) {
      logIgnoredFailure(error, "스레드 대화 잠금 해제 저장");
      unsaved.add(key);
    }
    setUnlocked(true);
  }
  return { unlocked, unlock };
}
