"""cross 진입점의 기존 컴파일러 보존과 Zig 인자 전달을 확인한다."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from scripts.shell_test_support import bash_executable


ROOT = Path(__file__).resolve().parent.parent


class LinuxCross(unittest.TestCase):
    def test_zig_override_preserves_each_argument_and_exit_code(self):
        with tempfile.TemporaryDirectory(prefix="aaa-zig ") as directory:
            zig = Path(directory) / "zig fixture"
            zig.write_text('#!/bin/bash\nprintf "%s\\n" "$@"\nexit 23\n', newline="\n")
            zig.chmod(0o755)
            result = subprocess.run(
                [bash_executable(), (ROOT / "scripts/cross/x86_64-linux-gnu-gcc").as_posix(),
                 "--target=x86_64-unknown-linux-gnu", "-c",
                 "source with spaces.c", "-DNAME=$literal"],
                env=dict(os.environ, AAA_ZIG=zig.as_posix()), capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 23)
            self.assertEqual(result.stdout.splitlines(),
                             ["cc", "-target", "x86_64-linux-gnu",
                              "--target=x86_64-linux-gnu", "-c",
                              "source with spaces.c", "-DNAME=$literal"])
            for arch in ("x86_64", "aarch64"):
                target = f"{arch}-unknown-linux-musl"
                for tool, args, expected in (
                    ("cc", [f"--target={target}", "-c", "source file.c"],
                     ["cc", "-target", f"{arch}-linux-musl", "-fsanitize-trap=undefined", "-c", "source file.c"]),
                    ("ar", ["cq", "lib.a", "source file.o"], ["ar", "cq", "lib.a", "source file.o"]),
                ):
                    with self.subTest(target=target, tool=tool):
                        result = subprocess.run(
                            [bash_executable(), (ROOT / f"scripts/cross/zig-musl-{tool}").as_posix(), *args],
                            env=dict(os.environ, TARGET=target, AAA_ZIG=zig.as_posix()), capture_output=True, text=True,
                        )
                        self.assertEqual(result.returncode, 23, result.stderr)
                        self.assertEqual(result.stdout.splitlines(), expected)

    @unittest.skipUnless(os.name == "posix", "Unix PATH·컴파일러 경로와 shebang 도구를 검사한다")
    def test_existing_compiler_and_linker_are_preserved(self):
        with tempfile.TemporaryDirectory(prefix="aaa-cross-") as directory:
            # Git 저장소가 아닌 사본에서 돈다. 실제 저장소에서 돌면 작업 기록 보관소에 가짜 실행이 남는다.
            root = Path(directory) / "root"
            (root / "scripts").mkdir(parents=True)
            for name in ("ci-local.sh", "ci-linux-clippy.sh", "workspace_metrics.py"):
                shutil.copyfile(ROOT / "scripts" / name, root / "scripts" / name)
            # PATH의 컴파일러가 먼저인지 보려면 뒤에 붙는 repo wrapper도 실행 파일로 있어야 한다.
            shutil.copytree(ROOT / "scripts/cross", root / "scripts/cross")
            cargo = Path(directory) / "cargo"
            cargo.write_text(
                '#!/bin/bash\ncommand -v x86_64-linux-gnu-gcc\n'
                'printf "%s\\n" "$CC_x86_64_unknown_linux_gnu" '
                '"$CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER" "$@"\n'
            )
            cargo.chmod(0o755)
            compiler = Path(directory) / "x86_64-linux-gnu-gcc"
            compiler.write_text('#!/bin/bash\nexit 0\n')
            compiler.chmod(0o755)
            env = dict(os.environ, PATH=directory + os.pathsep + os.environ["PATH"],
                       CC_x86_64_unknown_linux_gnu="/custom/old-zig-cc",
                       CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="/custom/linker")
            result = subprocess.run(["bash", "scripts/ci-local.sh", "--only", "linux-clippy",
                                     "--logs", str(Path(directory) / "logs"), "--tee"],
                                    cwd=root, env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            output = (Path(directory) / "logs/linux-clippy.log").read_text().splitlines()
            self.assertEqual(output[:3], [str(compiler), "/custom/old-zig-cc", "/custom/linker"])
            self.assertEqual(output[3:], ["clippy", "--profile", "verify", "--workspace", "--all-targets", "--locked",
                                         "--keep-going", "--target", "x86_64-unknown-linux-gnu",
                                         "--", "-D", "warnings"])
