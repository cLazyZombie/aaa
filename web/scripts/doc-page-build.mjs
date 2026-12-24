// 앱 밖 md 문서 페이지(plan §8.575)의 script·style 한 쌍. host가 page.js·page.css를 문서 HTML 안에 넣어 보내므로 다른 파일을 부르지
// 않는 한 덩이여야 한다. 앱 묶음과 따로 만들어 service worker 목록과 첫 화면 크기에 들지 않는다.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { build } from "vite";
import react from "@vitejs/plugin-react";

export async function buildDocPage(root, outDir) {
  await build({
    root, configFile: false, publicDir: false, logLevel: "warn",
    define: { "process.env.NODE_ENV": '"production"' },
    plugins: [react(), {
      // 문서 페이지의 CSP는 worker를 막는다: 강조는 그 자리에서 한다
      name: "doc-page-highlight", enforce: "pre",
      resolveId: (id) => (/\/highlightOffThread\.ts$/.test(id) ? join(root, "src/doc/highlightInline.ts") : undefined),
    }],
    build: {
      outDir, emptyOutDir: true, cssCodeSplit: false,
      lib: { entry: join(root, "src/doc/main.tsx"), formats: ["iife"], name: "aaaDoc", fileName: () => "page.js", cssFileName: "page" },
    },
  });
  // HTML 안에 그대로 들어간다: script를 일찍 닫거나 그 끝을 삼키는 글자가 없어야 한다
  const code = readFileSync(join(outDir, "page.js"), "utf8");
  if (/<\/script|<!--(?:(?!-->)[\s\S])*<script/i.test(code)) throw new Error("문서 페이지 script에 HTML을 끊는 글자가 있다");
  if (/<\/style/i.test(readFileSync(join(outDir, "page.css"), "utf8"))) throw new Error("문서 페이지 style에 HTML을 끊는 글자가 있다");
  const files = readdirSync(outDir).sort().join(" ");
  if (files !== "page.css page.js") throw new Error(`문서 페이지 묶음은 page.css·page.js 둘이어야 한다: ${files}`);
}
