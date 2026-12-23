// 목록 아래 구독 사용량 줄에 칩을 몇 개 두고 무엇을 「+N」으로 접는지 정한다(UsageMeters.tsx).

/** 자리가 있어도 이보다 많이 두지 않는다. 「+N」은 이 수에 들지 않는다 */
export const MAX_CHIPS = 6;

/** 칩 `limit`개를 둘 때 보이는 계정 자리. 앞에서부터 두고, Gemini(`gemini`, 없으면 -1)가 밀려나면 마지막 칸에 남긴다 */
export function pickChips(length: number, gemini: number, limit: number): number[] {
  const picked = Array.from({ length: Math.min(length, limit) }, (_, index) => index);
  if (gemini >= picked.length && picked.length > 0) picked[picked.length - 1] = gemini;
  return picked;
}

/** 폭 `room`에 들어가는 칩 수(1~MAX_CHIPS). 접히는 계정이 있으면 「+N」(`more`) 자리까지 센다 */
export function usageChipsThatFit(widths: readonly number[], gemini: number, more: number, gap: number, room: number): number {
  for (let count = Math.min(widths.length, MAX_CHIPS); count > 1; count -= 1) {
    const chips = pickChips(widths.length, gemini, count).reduce((sum, index) => sum + widths[index]!, 0) + gap * (count - 1);
    if (chips + (count < widths.length ? gap + more : 0) <= room) return count;
  }
  return 1;
}
