// 읽기를 한 번에 하나만 보낸다. 읽는 동안 온 요청은 끝난 뒤의 한 번으로 모이고, 기다린 요청은 모두 그 다음 읽기의 결과를 받는다.
// 큰 할 일 보드는 읽기 한 번이 여러 페이지라, 저장 직후 읽기·`tasks`·예약 사건이 겹치면 host를 그만큼 더 붙잡는다(t-3208).
export function coalescedRead<T>(read: () => Promise<T>): () => Promise<T> {
  let reading: Promise<T> | null = null;
  let again: Promise<T> | null = null;
  const run = (): Promise<T> => {
    if (reading) {
      const next = () => {
        again = null;
        return run();
      };
      again ??= reading.then(next, next);
      return again;
    }
    const p = read().finally(() => {
      if (reading === p) reading = null;
    });
    reading = p;
    return p;
  };
  return run;
}
