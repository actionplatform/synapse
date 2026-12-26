import os
import subprocess
import sys
import tempfile
import time

CASES = [
    ("sleep", "sleep 1 && echo ok", "ok"),
    ("variable", 'echo "shard $SYNAPSE_SHARD/${SYNAPSE_SHARDS}"', "shard 2/4"),
    ("substitution", 'test -n "$(hostname)" && echo "ok"', "ok"),
    ("hostname", "hostname", None),
    ("pipe", "printf 'b\\na\\nc\\n' | sort | head -n 2 | tr '\\n' ' '", "a b"),
    ("exit", "sh -c 'exit 7' || echo $?", "7"),
    ("arithmetic", "echo $((SYNAPSE_SHARD * 3 + 1))", "7"),
    ("loop", "for i in 1 2 3; do printf %s $i; done", "123"),
    ("big external pipe", "seq 1 200000 | tail -n 1", "200000"),
    ("big external to loop", "seq 1 5000 | while read -r x; do echo $x; done | tail -n 1", "5000"),
    ("big builtin to external", "for i in $(seq 1 5000); do echo line$i; done | wc -l | tr -d ' '", "5000"),
    ("big builtin to loop", "for i in $(seq 1 5000); do echo line$i; done | while read -r x; do echo $x; done | tail -n 1", "line5000"),
    ("big capture", "x=$(seq 1 50000); echo ${#x}", "288893"),
    ("devnull", "ls /nothing 2>/dev/null; echo done > /dev/null; echo ok", "ok"),
    ("redirect", "echo a > f && echo b >> f && cat f | tr -d '\\n'", "ab"),
    ("heredoc", "cat <<X\nhi $SYNAPSE_SHARD\nX", "hi 2"),
    ("grep sed awk", "echo 'one two' | grep -E 'o.e' | sed 's/two/2/' | awk '{print $2,$1}'", "2 one"),
    ("find xargs", "mkdir -p d/e && touch d/e/a.txt && find d -name '*.txt' | xargs -n1 basename", "a.txt"),
    ("mktemp", "f=$(mktemp) && echo x > \"$f\" && cat \"$f\"", "x"),
    ("tmp", "echo x > /tmp/synapse-check && cat /tmp/synapse-check", "x"),
    ("cd pwd", "mkdir -p a/b && cd a/b && basename \"$PWD\"", "b"),
    ("glob", "touch 1.q 2.q && echo *.q", "1.q 2.q"),
    ("npm", "npm --version > v && echo ok", "ok"),
    ("npx", "npx --version > v && echo ok", "ok"),
    ("node", "node -e \"console.log('a b')\"", "a b"),
    ("python args", "python -c 'import sys; print(sys.argv[1:])' 'a b' '*' 'q\"q' 'c\\\\'", "['a b', '*', 'q\"q', 'c\\\\\\\\']"),
    ("git", "git --version > v && echo ok", "ok"),
    ("script", "printf '#!/bin/sh\\necho run $1\\n' > s.sh && chmod +x s.sh && ./s.sh x", "run x"),
    ("sh script", "printf 'echo run $1\\n' > s.sh && sh s.sh x", "run x"),
    ("bash", "bash -c 'echo ok'", "ok"),
    ("uname", "uname -s", None),
    ("date", "date +%Y > v && echo ok", "ok"),
    ("sha256sum", "printf a | sha256sum | cut -c1-8", "ca978112"),
    ("background", "sleep 1 & wait; echo ok", "ok"),
    ("subshell", "(cd / && true) && echo ok", "ok"),
    ("test", "[ -f nothing ] || echo ok", "ok"),
    ("trap", "trap 'echo bye' EXIT; echo hi", "hi\nbye"),
    ("set -e", "set -e; false; echo no", ""),
    ("curl tar", "curl --version > v && tar --version > w && echo ok", "ok"),
    ("utf8", "echo 'ação' | cat", "ação"),
    ("missing", "nothing-here; echo $?", "127"),
    ("crlf", "echo ok\r\necho ko", None),
    ("kill", "sleep 30 & kill $! ; echo ok", "ok"),
    ("path colon", "export PATH=\"$PWD/bin:$PATH\"; mkdir -p bin; printf 'echo mine\\n' > bin/mine; chmod +x bin/mine; sleep 0 && echo ok", "ok"),
    ("timeout", "timeout 1 sleep 5; echo $?", "124"),
    ("gzip", "echo a > g && gzip g && gunzip g.gz && cat g", "a"),
]


def main():
    root = sys.argv[1]

    for shell in ("brush", "busybox"):
        folder = os.path.join(root, shell)
        path = [p for p in os.environ["PATH"].split(";") if "\\git\\" not in p.lower() or p.lower().endswith("\\cmd")]
        env = dict(os.environ, SYNAPSE_SHARD="2", SYNAPSE_SHARDS="4", PATH=";".join([folder, *path]))
        failed = 0

        for name, line, want in CASES:
            with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
                started = time.time()
                child = subprocess.Popen(
                    [os.path.join(folder, "sh.exe"), "-c", line],
                    cwd=work, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                )

                try:
                    out, _ = child.communicate(timeout=20)
                    out = out.decode("utf-8", "replace").replace("\r\n", "\n").strip()
                    code = child.returncode
                except subprocess.TimeoutExpired:
                    subprocess.run(["taskkill", "/T", "/F", "/PID", str(child.pid)], capture_output=True)
                    out, code = "HANG", -1

            state = "info" if want is None else "ok" if out == want else "FAIL"
            failed += state == "FAIL"
            detail = "" if state == "ok" else f" {code} {out[:300]!r}"
            print(f"{shell:8} {state:5} {name} {time.time() - started:.1f}s{detail}", flush=True)

        print(f"{shell}: {failed} failed of {len(CASES)}", flush=True)


main()
