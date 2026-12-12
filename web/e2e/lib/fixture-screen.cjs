// 카드 시험용 PTY의 화면 지시만 별도 경로로 보낸다. stdin은 실제 host 입력 검사용이다.
// 파일 변경 통지는 쓰기 완료를 뜻하지 않는다. 화면을 stdout에 쓴 뒤 같은 요청에 응답한다.
const http = require("node:http");

exports.screenModule = __filename;
exports.draw = (...lines) => "\x1b[2J\x1b[H" + lines.join("\r\n") + "\r\n";

exports.listen = (dir, screens) => {
  const server = http.createServer((req, res) => {
    const mode = req.url.slice(1);
    if (req.method !== "POST" || !Object.hasOwn(screens, mode)) return res.writeHead(400).end();
    process.stdout.write(screens[mode](), () => res.writeHead(204).end());
  });
  server.listen(dir + "/screen.sock", () => process.stdout.write(screens.prompt()));
};

exports.setScreen = (dir, mode) => new Promise((resolve, reject) => {
  const request = http.request({
    socketPath: dir + "/screen.sock", method: "POST", path: "/" + mode,
    agent: false, signal: AbortSignal.timeout(5000),
  }, response => {
    response.resume();
    response.on("error", reject);
    response.on("end", () => response.statusCode === 204 ? resolve() : reject(new Error("화면 지시 실패: " + mode)));
  });
  request.on("error", reject);
  request.end();
});
