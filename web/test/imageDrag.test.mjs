import assert from "node:assert/strict";
import { test } from "node:test";
import { imageDrag, hasAttachment, readImage, takeAttachment } from "../src/imageDrag.ts";
import { draftImagePaths, imagePaths, insertLeadingMention, removeMention } from "../src/herdr/composerImages.ts";

test("바깥 웹 그림과 위조된 끌기 표지는 파일이 함께 있어도 받지 않는다", () => {
  const files = [new File(["a"], "a.png", { type: "image/png" })];
  for (const type of ["text/uri-list", "text/html", "application/x-aaa-image"]) {
    const data = { types: [type, "Files"], files };
    assert.equal(hasAttachment(data), false);
    assert.equal(takeAttachment(data), null);
  }
  assert.equal(hasAttachment({ types: ["text/plain"] }), false);
  assert.equal(hasAttachment({ types: ["application/x-aaa-pane-row"] }), false);
  assert.deepEqual(takeAttachment({ types: ["Files"], files }), { files });
});

test("그림 원본은 권한 거부, 다른 형식, 빈 파일과 16 MiB 초과를 거른다", async t => {
  const image = { src: "/api/v1/chat-media/r-1234/pic.png", name: "pic.png" };
  const responses = [
    new Response(null, { status: 403 }),
    new Response("body", { headers: { "content-type": "text/html" } }),
    new Response(null, { headers: { "content-type": "image/png" } }),
    new Response("x", { headers: { "content-type": "image/png", "content-length": "16777217" } }),
    new Response("image", { headers: { "content-type": "image/png" } }),
  ];
  t.mock.method(globalThis, "fetch", async (url, options) => {
    assert.equal(url, image.src);
    assert.equal(options.mode, "same-origin");
    assert.equal(options.credentials, "same-origin");
    assert.equal(options.redirect, "error");
    return responses.shift();
  });
  for (const message of [/403/, /PNG/, /16MiB/, /16MiB/]) await assert.rejects(readImage(image), message);
  const file = await readImage(image);
  assert.equal(file.type, "image/png");
  assert.equal(file.name, "pic.png");
  assert.equal(await file.text(), "image");
});

test("같은 그림을 여러 번 붙이고 뺄 때 명령어와 경로 순서를 보존한다", () => {
  const a = "@a.png ", b = "@b.png ";
  const { text } = insertLeadingMention("/do @a.png @b.png @a.png 설명", b, [a, b, a]);
  assert.equal(text, "/do @a.png @b.png @a.png @b.png 설명");
  assert.deepEqual(draftImagePaths(text), ["a.png", "b.png", "a.png", "b.png"]);
  assert.deepEqual(imagePaths(text), ["a.png", "b.png"]);
  assert.equal(removeMention(text, a, 1), "/do @a.png @b.png @b.png 설명");
  assert.equal(removeMention(text, b, 0), "/do @a.png @a.png @b.png 설명");
  assert.equal(removeMention(text, b, 2), text);
});

test("크게 보기의 절대 주소도 같은 출처의 허용된 그림만 끈다", t => {
  globalThis.location = new URL("https://example.test");
  t.after(() => { delete globalThis.location; });
  const path = "/api/v1/projects/demo/asks/q-1234/library/test.png";
  assert.equal(imageDrag(location.origin + path).draggable, true);
  for (const src of ["https://outside.test" + path, "//outside.test" + path, "/api/v1/other.png", "/f/a/../a/pic.png"]) {
    assert.equal(imageDrag(src).draggable, undefined);
  }
});
