#!/usr/bin/env python3
"""Smoke test of release binaries: the bundled dictionaries' licence and the third-party notices
shipped with them, each one's --version, a PDF export from the CLI, the language server's and the MCP server's
initialise and shutdown, and the app staying up on a fixture workspace.

usage: packaging/smoke-test.py <directory with the binaries> [--no-app] [--expect-signed]
                               [--expect-version <version>] [--only <binary>[,<binary>…]]

With --only just the binaries named are checked, for an archive holding some of them, such as
the standalone Windows CLI zip (#806); without it, every one in BINARIES.

With --expect-version every binary's --version must give exactly that version, the tag's, so a
package never reports another release than it is published as.

With --expect-signed it also checks the signatures: on macOS every binary passes
`codesign --verify --strict` with the hardened runtime and a Developer ID, and the app bundle
around them passes Gatekeeper (`spctl`); on Windows every executable's Authenticode signature
is valid.

Run from the repository root, which holds the fixtures. Exits non-zero on the first failure.
"""

import json
import os
import subprocess
import sys
import tempfile
import time

FIXTURES = os.path.join("tests", "fixtures")
TIMEOUT = 120

# Where each package puts the dictionaries' licence, from the folder holding the binaries:
# beside them (the Windows zip), in the app bundle's resources (macOS), or with the package's
# documentation (deb, rpm, AppImage).
LICENCE_PLACES = [
    os.path.join("licenses", "SCOWL.txt"),
    os.path.join("..", "Resources", "licenses", "SCOWL.txt"),
    os.path.join("..", "share", "doc", "adocfoundry", "SCOWL.txt"),
]


def binary(directory, name):
    path = os.path.join(directory, name + (".exe" if os.name == "nt" else ""))
    if not os.path.isfile(path):
        sys.exit(f"missing binary: {path}")
    return path


def check(condition, message):
    if not condition:
        sys.exit(f"FAILED: {message}")
    print(f"ok: {message}")


def version_reported(name, stdout, expected):
    """Whether `stdout` of `name --version` names the binary and, when `expected` is given,
    exactly that version."""
    words = stdout.split()
    if len(words) < 2 or words[0] != name:
        return False
    return expected is None or words[1] == expected


def versions(directory, expected=None, names=None):
    for name in names or BINARIES:
        output = subprocess.run(
            [binary(directory, name), "--version"],
            capture_output=True, text=True, timeout=TIMEOUT,
        )
        wanted = f" (expected {expected})" if expected else ""
        check(output.returncode == 0 and version_reported(name, output.stdout, expected),
              f"{name} --version: {output.stdout.strip()}{wanted}")


def licence_path(directory):
    """The dictionaries' licence shipped with the binaries in `directory`, or None."""
    for place in LICENCE_PLACES:
        path = os.path.join(directory, place)
        if os.path.isfile(path):
            return path
    return None


def licence(directory):
    path = licence_path(directory)
    with open(path or os.devnull, encoding="utf-8") as file:
        text = file.read()
    check("Kevin Atkinson" in text, f"the dictionaries' licence ships with the binaries: {path}")


def notices_path(directory):
    """The third-party notices, beside the dictionaries' licence, shipped with the binaries in
    `directory`, or None."""
    licence = licence_path(directory)
    path = licence and os.path.join(os.path.dirname(licence), "THIRD-PARTY-NOTICES.txt")
    return path if path and os.path.isfile(path) else None


def notices(directory):
    path = notices_path(directory)
    with open(path or os.devnull, encoding="utf-8") as file:
        text = file.read()
    check(text.startswith("Third-party notices for AdocFoundry") and "\ngpui-pre " in text,
          f"the third-party notices ship with the binaries: {path}")


def pdf_export(directory):
    with tempfile.TemporaryDirectory() as out:
        pdf = os.path.join(out, "article.pdf")
        page = os.path.join(FIXTURES, "pdf", "reference", "article.adoc")
        output = subprocess.run(
            [binary(directory, "adocfoundry-cli"), "pdf", page, "--output", pdf],
            capture_output=True, text=True, timeout=TIMEOUT,
        )
        with open(pdf, "rb") if os.path.isfile(pdf) else open(os.devnull, "rb") as file:
            head = file.read(5)
        check(output.returncode == 0 and head == b"%PDF-",
              f"adocfoundry-cli pdf writes a PDF {output.stderr.strip()}")


def docx_export(directory):
    """The binaries are built with Word export: a page becomes a .docx package (a ZIP)."""
    with tempfile.TemporaryDirectory() as out:
        docx = os.path.join(out, "article.docx")
        page = os.path.join(FIXTURES, "pdf", "reference", "article.adoc")
        output = subprocess.run(
            [binary(directory, "adocfoundry-cli"), "docx", page, "--output", docx],
            capture_output=True, text=True, timeout=TIMEOUT,
        )
        with open(docx, "rb") if os.path.isfile(docx) else open(os.devnull, "rb") as file:
            head = file.read(4)
        check(output.returncode == 0 and head == b"PK\x03\x04",
              f"adocfoundry-cli docx writes a Word document {output.stderr.strip()}")


def kindle_export(directory):
    """The binaries are built with Kindle export: a page becomes an AZW3 (a BOOKMOBI database)
    and a KFX (a CONT container), each its own format."""
    page = os.path.join(FIXTURES, "pdf", "reference", "article.adoc")
    for extension, offset, magic in (("azw3", 60, b"BOOKMOBI"), ("kfx", 0, b"CONT")):
        with tempfile.TemporaryDirectory() as out:
            book = os.path.join(out, "article." + extension)
            output = subprocess.run(
                [binary(directory, "adocfoundry-cli"), "kindle", page, "--output", book],
                capture_output=True, text=True, timeout=TIMEOUT,
            )
            with open(book, "rb") if os.path.isfile(book) else open(os.devnull, "rb") as file:
                head = file.read(offset + len(magic))[offset:]
            check(output.returncode == 0 and head == magic,
                  f"adocfoundry-cli kindle writes {extension} {output.stderr.strip()}")


def lsp_message(payload):
    body = json.dumps(payload).encode()
    return b"Content-Length: %d\r\n\r\n%s" % (len(body), body)


def language_server(directory):
    root = os.path.abspath(os.path.join(FIXTURES, "references"))
    messages = b"".join([
        lsp_message({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                     "params": {"capabilities": {}, "rootUri": "file://" + root.replace("\\", "/")}}),
        lsp_message({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
        lsp_message({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}),
        lsp_message({"jsonrpc": "2.0", "method": "exit"}),
    ])
    output = subprocess.run([binary(directory, "adoc-ls"), "--stdio"], input=messages,
                            capture_output=True, timeout=TIMEOUT)
    check(output.returncode == 0 and b'"serverInfo"' in output.stdout
          and b'"adoc.renderPreview"' in output.stdout,
          "adoc-ls initialises and shuts down")


def mcp_server(directory):
    root = os.path.join(FIXTURES, "references")
    messages = "\n".join(json.dumps(message) for message in [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize",
         "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "smoke-test", "version": "0"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    ]) + "\n"
    process = subprocess.Popen([binary(directory, "adoc-mcp"), root], stdin=subprocess.PIPE,
                               stdout=subprocess.PIPE, text=True)
    process.stdin.write(messages)
    process.stdin.flush()
    replies = [json.loads(process.stdout.readline()) for _ in range(2)]
    process.stdin.close()
    process.wait(timeout=TIMEOUT)
    tools = [tool["name"] for tool in replies[1]["result"]["tools"]]
    check(replies[0]["result"]["serverInfo"]["name"] == "adoc-mcp" and "read_page" in tools,
          "adoc-mcp initialises, lists its tools and shuts down")


def app(directory):
    root = os.path.join(FIXTURES, "antora-single-component")
    process = subprocess.Popen([binary(directory, "adocfoundry"), root])
    time.sleep(15)
    alive = process.poll() is None
    process.kill()
    process.wait()
    check(alive, "adocfoundry stays up on a fixture workspace")


BINARIES = ["adocfoundry", "adocfoundry-cli", "adoc-ls", "adoc-mcp"]


def run_quietly(command):
    """`command`'s exit status and its output and errors together."""
    output = subprocess.run(command, capture_output=True, text=True, timeout=TIMEOUT)
    return output.returncode, output.stdout + output.stderr


def signature_problems(directory, platform=sys.platform, run=run_quietly, names=None):
    """What is wrong with the signatures of the binaries `names` (every one by default) in
    `directory`: empty when every one is signed as a release must be. `run` runs a command,
    giving its status and output."""
    names = names or BINARIES
    problems = []
    if platform == "darwin":
        for name in names:
            path = os.path.join(directory, name)
            status, output = run(["codesign", "--verify", "--strict", "--verbose=2", path])
            if status != 0:
                problems.append(f"{name}: codesign --verify failed: {output.strip()}")
                continue
            status, output = run(["codesign", "--display", "--verbose=2", path])
            if "Authority=Developer ID Application" not in output:
                problems.append(f"{name}: not signed with a Developer ID")
            if "runtime" not in output:
                problems.append(f"{name}: no hardened runtime")
        # The binaries are in AdocFoundry.app/Contents/MacOS, when the app is among them.
        if "adocfoundry" in names:
            bundle = os.path.dirname(os.path.dirname(os.path.abspath(directory)))
            status, output = run(["spctl", "--assess", "--type", "execute", "-vv", bundle])
            if status != 0:
                problems.append(f"Gatekeeper rejects {bundle}: {output.strip()}")
    elif platform == "win32":
        for name in names:
            path = os.path.join(directory, name + ".exe")
            status, output = run(["powershell", "-NoProfile", "-Command",
                                  f"(Get-AuthenticodeSignature -LiteralPath '{path}').Status"])
            if status != 0 or output.strip() != "Valid":
                problems.append(f"{name}.exe: Authenticode signature is {output.strip() or 'missing'}")
    else:
        problems.append(f"no signature check on {platform}")
    return problems


def signatures(directory, names):
    problems = signature_problems(directory, names=names)
    for problem in problems:
        print(f"  {problem}")
    check(not problems, "the binaries are signed")


def selected(argv):
    """The binaries `argv` asks to check: those --only names, in BINARIES' order, else all."""
    if "--only" not in argv:
        return BINARIES
    at = argv.index("--only") + 1
    names = argv[at].split(",") if at < len(argv) else []
    if not names or any(name not in BINARIES for name in names):
        sys.exit(__doc__)
    return [name for name in BINARIES if name in names]


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    directory = sys.argv[1]
    names = selected(sys.argv)
    if "--expect-signed" in sys.argv:
        signatures(directory, names)
    expected = None
    if "--expect-version" in sys.argv:
        at = sys.argv.index("--expect-version") + 1
        if at >= len(sys.argv):
            sys.exit(__doc__)
        expected = sys.argv[at]
    licence(directory)
    notices(directory)
    versions(directory, expected, names)
    if "adocfoundry-cli" in names:
        pdf_export(directory)
        docx_export(directory)
        kindle_export(directory)
    if "adoc-ls" in names:
        language_server(directory)
    if "adoc-mcp" in names:
        mcp_server(directory)
    if "adocfoundry" in names and "--no-app" not in sys.argv:
        app(directory)


if __name__ == "__main__":
    main()
