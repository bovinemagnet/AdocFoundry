"""Tests that a release is published only once CI has passed on the tagged commit, and only
when the tag matches the version the files give.

Run with: python3 -m unittest discover -s packaging -p 'test_*.py'
"""

import os
import re
import tomllib
import unittest

WORKFLOWS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".github", "workflows")
NEXTEST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".config", "nextest.toml")


def read(name):
    with open(os.path.join(WORKFLOWS, name), encoding="utf-8") as workflow:
        return workflow.read()


def jobs(text):
    """Each job's lines, by name, read from the indentation under `jobs:`."""
    found = {}
    body = text.split("\njobs:\n", 1)[1]
    name = None
    for line in body.splitlines():
        heading = re.match(r"^  ([A-Za-z0-9_-]+):\s*$", line)
        if heading:
            name = heading.group(1)
            found[name] = []
        elif name and (line.startswith("    ") or not line.strip()):
            found[name].append(line)
        elif line.strip() and not line.startswith(" "):
            break
    return found


def needs(lines):
    for line in lines:
        match = re.match(r"^    needs:\s*\[(.*)\]\s*$", line)
        if match:
            return [need.strip() for need in match.group(1).split(",")]
        match = re.match(r"^    needs:\s*(\S+)\s*$", line)
        if match:
            return [match.group(1)]
    return []


class ReleaseWaitsForCi(unittest.TestCase):
    def test_the_release_runs_ci_on_the_tagged_commit(self):
        release = jobs(read("release.yml"))
        callers = [
            name
            for name, lines in release.items()
            if any(re.match(r"^    uses:\s*\./\.github/workflows/ci\.yml\s*$", line) for line in lines)
        ]
        self.assertEqual(len(callers), 1, "one job of release.yml runs ci.yml")
        self.assertIn(callers[0], needs(release["publish"]), "publish waits for CI")
        self.assertIn("smoke", needs(release["publish"]), "publish still waits for the smoke tests")

    def test_ci_that_passed_on_main_is_not_run_again(self):
        # A tag is pushed on a commit of main, whose own CI run is usually still going: the
        # release waits for it and reuses it, and runs CI itself only without a passed one.
        release = jobs(read("release.yml"))
        check = "\n".join(release["ci-passed"])
        self.assertIn('packaging/ci-result.py "$GITHUB_REPOSITORY" "$GITHUB_SHA"', check)
        self.assertRegex(check, r"permissions:\n\s+actions: read\n")
        self.assertIn("version", needs(release["ci-passed"]))
        ci = "\n".join(release["ci"])
        self.assertIn("ci-passed", needs(release["ci"]))
        # A failed or timed-out check still runs CI.
        self.assertIn(
            "if: always() && needs.version.result == 'success' && "
            "needs.ci-passed.outputs.passed != 'true'",
            ci,
        )
        publish = "\n".join(release["publish"])
        self.assertIn("ci-passed", needs(release["publish"]))
        # Published only when the packages' smoke tests passed and CI passed, here or on main.
        self.assertIn("needs.smoke.result == 'success'", publish)
        self.assertIn(
            "(needs.ci.result == 'success' || needs.ci-passed.outputs.passed == 'true')", publish
        )
        self.assertIn("startsWith(github.ref, 'refs/tags/')", publish)

    def test_tag_check_precedes_build(self):
        release = jobs(read("release.yml"))
        checks = [
            name
            for name, lines in release.items()
            if any("packaging/release-version.py check" in line for line in lines)
        ]
        self.assertEqual(checks, ["version"], "one job checks the tag against the files")
        check = "\n".join(release["version"])
        self.assertIn('"${GITHUB_REF_NAME#v}"', check, "the tag's version is the one checked")
        self.assertIn("startsWith(github.ref, 'refs/tags/')", check, "only a tag is checked")
        # Nothing is built, tested or published until the tag has been checked.
        for name in ["ci", "macos-build", "macos", "windows", "linux", "flatpak"]:
            self.assertIn("version", needs(release[name]), f"{name} waits for the version check")

    def test_the_macos_app_is_built_for_apple_silicon_alone(self):
        # Only Apple silicon is built (#494): the Intel build was compiled at release time and
        # never tested. `macos-build` builds on its own runner and `macos` packages what it built.
        text = read("release.yml")
        release = jobs(text)
        build = "\n".join(release["macos-build"])
        self.assertIn("TARGET: aarch64-apple-darwin", build)
        self.assertIn('cargo build --release --target "$TARGET"', build)
        self.assertIn("name: macos-binaries", build)
        package = "\n".join(release["macos"])
        self.assertIn("macos-build", needs(release["macos"]))
        self.assertIn("name: macos-binaries", package)
        self.assertNotIn("cargo build", package, "packaging builds nothing")
        for gone in ["x86_64-apple-darwin", "lipo", "macos-universal"]:
            self.assertNotIn(gone, text)
        self.assertIn('"dist/$bin-$version-macos-arm64.tar.gz"', package)
        bundle = read_root("packaging/macos/bundle.sh")
        self.assertIn('dmg="$out/AdocFoundry-$version-macos-arm64.dmg"', bundle)
        self.assertNotIn("universal", bundle)

    def test_the_app_is_built_apart_from_the_other_binaries(self):
        # Built together, the command-line tools would take the app's features (collaboration
        # and `yrs`) through Cargo's feature unification (COLLAB design §3).
        release = jobs(read("release.yml"))
        flatpak = read_root("packaging/flatpak/io.github.bovinemagnet.AdocFoundry.yml")
        builds = [
            line
            for lines in release.values()
            for line in lines
            if "cargo build --release" in line
        ] + [line for line in flatpak.splitlines() if "cargo --offline build" in line]
        self.assertTrue(builds)
        for line in builds:
            if "-p adocfoundry " in line + " ":
                self.assertNotRegex(line, r"-p (adocfoundry-cli|adoc-ls|adoc-mcp)\b", line)
        apps = [line for line in builds if re.search(r"-p adocfoundry(\s|$)", line)]
        # macOS (one job for both architectures), Windows, Linux and the Flatpak.
        self.assertEqual(len(apps), 4, "the app is built alone on every platform and in the Flatpak")

    def test_only_the_packages_are_published(self):
        # Each platform's packages, by name: not the macOS jobs' binaries, nor the Flatpak bundle,
        # which stays with the run, whichever has finished by then.
        publish = "\n".join(jobs(read("release.yml"))["publish"])
        downloads = re.findall(
            r"uses: actions/download-artifact@\S+[^\n]*\n\s+with:\n((?:\s{10}\S[^\n]*\n)+)", publish
        )
        chosen = sorted(
            re.search(r"(?:name|pattern): (\S+)", step).group(1) for step in downloads
        )
        self.assertEqual(chosen, ["linux-*", "macos", "windows-*"])

    def test_the_linux_cli_is_built_for_musl_and_tried_where_it_is_for(self):
        # #811: the glibc build needs glibc 2.35, so the CLI is also built statically against
        # musl, checked to need no shared library, and run in Alpine and RHEL 8's userland
        # before anything is published.
        release = jobs(read("release.yml"))
        build = "\n".join(release["linux-musl"])
        self.assertIn("TARGET: ${{ matrix.arch }}-unknown-linux-musl", build)
        self.assertIn('cargo build --release --locked --target "$TARGET" -p adocfoundry-cli', build)
        self.assertNotRegex(build, r"-p (adocfoundry|adoc-ls|adoc-mcp)\s", "the CLI alone")
        self.assertIn("grep -q NEEDED", build)
        self.assertIn("linux-${{ matrix.arch }}-musl.tar.gz", build)
        self.assertIn("name: linux-musl-${{ matrix.arch }}", build)
        smoke = "\n".join(release["smoke-musl"])
        self.assertEqual(needs(release["smoke-musl"]), ["linux-musl"])
        images = re.findall(r"^\s+- (\S+/\S+)$", smoke, re.MULTILINE)
        self.assertEqual(len(images), 2, images)
        self.assertTrue(any("/alpine:" in image for image in images), images)
        self.assertTrue(any("/ubi8/" in image for image in images), images)
        for image in images:
            self.assertRegex(image, r"@sha256:[0-9a-f]{64}$", f"{image} is not pinned to a digest")
        self.assertIn("--network none", smoke)
        for step in ("--version", " check ", " pdf "):
            self.assertIn(step, smoke)
        publish = jobs(read("release.yml"))["publish"]
        self.assertIn("smoke-musl", needs(publish))
        self.assertIn("needs.smoke-musl.result == 'success'", "\n".join(publish))

    def test_the_windows_cli_and_mcp_server_have_zips_of_their_own(self):
        # #806: a build tool downloads the CLI alone, as on Linux and macOS, not the whole app.
        # Each zip holds the signed executable and the licences, and is tried before publishing.
        release = jobs(read("release.yml"))
        windows = "\n".join(release["windows"])
        for name in ("adocfoundry-cli", "adoc-mcp", "adoc-ls"):
            self.assertIn(
                f'Compress-Archive -Path "$bin/{name}.exe",$licenses '
                f'-DestinationPath "dist/{name}-$version-windows-${{{{ matrix.arch }}}}.zip"',
                windows,
            )
        # Zipped after signing, so the zips hold the signed executables.
        self.assertLess(windows.index("- name: Sign the executables"), windows.index("adocfoundry-cli-$version-windows"))
        smoke = "\n".join(release["smoke"])
        self.assertIn("for name in adocfoundry-cli adoc-mcp; do", smoke)
        self.assertIn('zips=(artefacts/"$name"-*-windows-x64.zip)', smoke)
        self.assertIn('--only "$name"', smoke)
        # Windows matches names regardless of case, so the app's zip is found case-sensitively,
        # never `AdocFoundry-*.zip`, which would take adocfoundry-cli-*.zip too.
        self.assertNotIn("artefacts/AdocFoundry-*.zip", smoke)
        self.assertIn('Where-Object { $_.Name -clike "AdocFoundry-*" }', smoke)

    def test_the_flatpak_runtimes_are_writable_before_the_build(self):
        # The image's runtimes lie in its lower layer, where flatpak cannot move their folders:
        # once Flathub published newer ones, updating them failed with "Invalid cross-device
        # link" and flatpak-builder crashed (v0.11.0). A copy lives in the container's own layer.
        flatpak = "\n".join(jobs(read("release.yml"))["flatpak"])
        copy = flatpak.find("cp -a /var/lib/flatpak ")
        build = flatpak.find("uses: flatpak/flatpak-github-actions/flatpak-builder@")
        self.assertNotEqual(copy, -1, "the installation is copied into the container's layer")
        self.assertNotEqual(build, -1)
        self.assertLess(copy, build, "before flatpak-builder updates the runtimes")

    def test_the_release_is_published_with_its_changelog_section(self):
        publish = "\n".join(jobs(read("release.yml"))["publish"])
        self.assertIn('packaging/release-version.py notes "${GITHUB_REF_NAME#v}"', publish)
        self.assertRegex(publish, r"body_path:\s*\S+")

    def test_the_smoke_test_expects_the_tags_version(self):
        smoke = "\n".join(jobs(read("release.yml"))["smoke"])
        self.assertIn("--expect-version", smoke)

    def test_ci_can_be_called_and_does_not_also_run_on_tags(self):
        ci = read("ci.yml")
        triggers = ci.split("\njobs:\n", 1)[0]
        self.assertRegex(triggers, r"(?m)^  workflow_call:", "release.yml can call ci.yml")
        # A tag runs CI once, through the release.
        self.assertNotRegex(triggers, r"(?m)^\s+tags:")


def workflows():
    return sorted(name for name in os.listdir(WORKFLOWS) if name.endswith((".yml", ".yaml")))


class BenchmarksInCi(unittest.TestCase):
    """CI holds the benchmarks to the CI tier, generous ceilings and growth with size, since a
    shared runner's speed varies by about 1.5x from run to run; the budgets themselves are a
    release's (#612)."""

    def test_the_engine_benches_are_judged_for_ci(self):
        bench = "\n".join(jobs(read("ci.yml"))["bench"])
        self.assertIn("run: cargo xtask bench ci", bench)
        self.assertNotIn("cargo bench", bench, "the tier judges what the bench measured")

    def test_typing_is_held_to_the_ci_ceiling(self):
        typing = "\n".join(jobs(read("ci.yml"))["typing"])
        self.assertRegex(typing, r"ADOCFOUNDRY_TYPING_TIER: ci\b")


class DocxWithoutTypst(unittest.TestCase):
    """DOCX export builds without Typst (docs/prd/PRD-AdocFoundry_DOCX_Export.md, test 3):
    `cargo xtask layers` checks the dependency tree, and CI compiles the engine that way, since
    the workspace's own build turns every feature on together (#619)."""

    def test_the_engine_is_compiled_with_docx_and_without_typst(self):
        lint = "\n".join(jobs(read("ci.yml"))["lint"])
        self.assertIn("run: cargo check -p adoc-engine --no-default-features --features docx", lint)


class EpubCheck(unittest.TestCase):
    """EPUBCheck checks the EPUB exports in a job of its own, never in the tests or the build
    (docs/prd/PRD-AdocFoundry_EPUB_Export.md §7 and §14): a pinned release, its checksum checked
    before it runs, warnings failing the job."""

    def test_epubcheck_is_pinned_and_checked(self):
        job = "\n".join(jobs(read("ci.yml"))["epubcheck"])
        self.assertRegex(job, r"EPUBCHECK_VERSION: \d+\.\d+\.\d+\n")
        self.assertRegex(job, r"EPUBCHECK_SHA256: [0-9a-f]{64}\n")
        self.assertIn("sha256sum -c", job)
        self.assertIn("--failonwarnings", job)
        self.assertIn("SOURCE_DATE_EPOCH", job)

    def test_no_other_job_runs_java(self):
        for name, lines in jobs(read("ci.yml")).items():
            if name != "epubcheck":
                self.assertNotIn("java -jar", "\n".join(lines), name)


class EpubBuildsAlone(unittest.TestCase):
    """EPUB export builds without Typst or another exporter
    (docs/prd/PRD-AdocFoundry_EPUB_Export.md, test 5): `cargo xtask layers` checks the
    dependency tree, and CI compiles the engine that way."""

    def test_the_engine_is_compiled_with_epub_alone(self):
        lint = "\n".join(jobs(read("ci.yml"))["lint"])
        self.assertIn("run: cargo check -p adoc-engine --no-default-features --features epub", lint)


class DocBookBuildsAlone(unittest.TestCase):
    """DocBook export builds without Typst or another exporter
    (docs/prd/PRD-AdocFoundry_DocBook_Export.md, test 5): `cargo xtask layers` checks the
    dependency tree, and CI compiles the engine that way."""

    def test_the_engine_is_compiled_with_docbook_alone(self):
        lint = "\n".join(jobs(read("ci.yml"))["lint"])
        self.assertIn("run: cargo check -p adoc-engine --no-default-features --features docbook", lint)


class KindleBuildsAlone(unittest.TestCase):
    """Kindle export builds without Typst or another exporter
    (docs/prd/PRD-AdocFoundry_Kindle_Export.md, test 2): `cargo xtask layers` checks the
    dependency tree, and CI compiles the engine that way."""

    def test_the_engine_is_compiled_with_kindle_alone(self):
        lint = "\n".join(jobs(read("ci.yml"))["lint"])
        self.assertIn("run: cargo check -p adoc-engine --no-default-features --features kindle", lint)


class WorkflowsAreReproducible(unittest.TestCase):
    """A run uses the same actions and tools next month as today, and a hung job is stopped."""

    def test_every_job_has_a_time_limit(self):
        for name in workflows():
            for job, lines in jobs(read(name)).items():
                # A job that calls another workflow takes its jobs' limits.
                if any(re.match(r"^    uses:", line) for line in lines):
                    continue
                self.assertTrue(
                    any(re.match(r"^    timeout-minutes:\s*\d+\s*$", line) for line in lines),
                    f"{name}: job {job} has no timeout-minutes",
                )

    def test_actions_are_pinned_to_a_commit(self):
        for name in workflows():
            for number, line in enumerate(read(name).splitlines(), 1):
                match = re.match(r"^\s*(?:-\s+)?uses:\s*(\S+)(.*)$", line)
                if not match or match.group(1).startswith("./"):
                    continue
                self.assertRegex(
                    match.group(1),
                    r"^[\w.-]+/[\w./-]+@[0-9a-f]{40}$",
                    f"{name}:{number}: {match.group(1)} is not pinned to a commit",
                )
                self.assertRegex(
                    match.group(2),
                    r"#\s*v\d+(\.\d+)*",
                    f"{name}:{number}: the pinned commit has no version comment",
                )

    def test_tools_are_installed_at_pinned_versions(self):
        for name in workflows():
            text = read(name)
            # `--locked` alone pins a tool's dependencies, not the tool; with `--version` both
            # are fixed, and Cargo checks every crate against the registry's checksums. An
            # installer action falls back to unchecked downloads for tools it has no hash for.
            self.assertNotIn("taiki-e/install-action", text, f"{name}: install tools with cargo")
            for command in re.findall(r"cargo install\b[^\n]*", text):
                self.assertRegex(
                    command,
                    r"^cargo install [\w-]+ --version \d+\.\d+\.\d+ --locked$",
                    f"{name}: {command}",
                )

    def test_checkouts_keep_no_credentials(self):
        # Nothing pushes with git; the token stays out of .git/config for every later step.
        for name in workflows():
            lines = read(name).splitlines()
            for number, line in enumerate(lines):
                if re.match(r"^\s*-\s+uses:\s*actions/checkout@", line):
                    step = []
                    for following in lines[number + 1 :]:
                        if re.match(r"^\s*-\s", following) or not following.startswith(" " * 8):
                            break
                        step.append(following)
                    self.assertTrue(
                        any(re.match(r"^\s+persist-credentials:\s*false\s*$", s) for s in step),
                        f"{name}:{number + 1}: checkout keeps its credentials",
                    )

    def test_downloads_are_versioned_and_checked(self):
        for name in workflows():
            text = read(name)
            self.assertNotIn("/download/continuous/", text, f"{name} downloads a moving build")
        linux = "\n".join(jobs(read("release.yml"))["linux"])
        self.assertIn("sha256sum -c", linux, "linuxdeploy is checked before it runs")

    def test_a_superseded_pull_request_run_is_cancelled(self):
        ci = read("ci.yml").split("\njobs:\n", 1)[0]
        self.assertRegex(ci, r"(?m)^concurrency:")
        self.assertIn("cancel-in-progress: ${{ github.event_name == 'pull_request' }}", ci)

    def test_a_hung_test_on_windows_is_stopped_and_named(self):
        # Windows runs have hung in a different test each time (#391). libtest waits for the
        # job's time limit and names no test; nextest stops one that outlives its own limit.
        test = "\n".join(jobs(read("ci.yml"))["test"])
        self.assertRegex(
            test,
            r"if: runner\.os == 'Windows'\n\s+run: cargo nextest run --workspace "
            r"--exclude adocfoundry --profile ci\n",
        )
        self.assertRegex(
            test,
            r"if: runner\.os != 'Windows'\n\s+run: cargo test --workspace "
            r"--exclude adocfoundry --no-fail-fast\n",
        )
        with open(NEXTEST, "rb") as config:
            profile = tomllib.load(config)["profile"]["ci"]
        timeout = profile["slow-timeout"]
        limit = int(timeout["period"].removesuffix("s")) * timeout["terminate-after"]
        # Long enough for the slowest test seen on Windows (about three minutes), and far
        # short of the job's two hours.
        self.assertGreaterEqual(limit, 6 * 60)
        self.assertLessEqual(limit, 15 * 60)
        self.assertIs(profile["fail-fast"], False, "every failure is reported")


class FuzzWorkflow(unittest.TestCase):
    """fuzz.yml beyond what WorkflowsAreReproducible checks of every workflow."""

    def test_it_reads_only(self):
        fuzz = read("fuzz.yml")
        self.assertRegex(fuzz.split("\njobs:\n", 1)[0], r"(?m)^permissions:\n  contents: read$")

    def test_fuzzing_runs_only_on_schedule_or_by_hand(self):
        fuzz = jobs(read("fuzz.yml"))
        run = "\n".join(fuzz["fuzz"])
        self.assertIn("-max_total_time=300", run)
        self.assertIn("github.event_name == 'schedule'", run)
        self.assertIn("if: failure()", run, "crashes are uploaded")
        build = "\n".join(fuzz["build"])
        self.assertIn("cargo +nightly fuzz build", build)
        self.assertNotIn("fuzz run", build)


ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")


def read_root(name):
    with open(os.path.join(ROOT, name), encoding="utf-8") as file:
        return file.read()


class DocsWorkflow(unittest.TestCase):
    """docs.yml builds the Antora site on pull requests and deploys it to Pages from main."""

    def test_a_pull_request_builds_but_never_deploys(self):
        docs = read("docs.yml")
        triggers = docs.split("\njobs:\n", 1)[0]
        self.assertRegex(triggers, r"(?m)^  pull_request:")
        self.assertRegex(triggers, r"(?m)^  push:\n    branches: \[main\]")
        self.assertRegex(triggers, r"(?m)^  workflow_dispatch:")
        self.assertRegex(triggers, r"(?m)^permissions:\n  contents: read$")
        found = jobs(docs)
        build = "\n".join(found["build"])
        self.assertIn("run: ./gradlew antora", build)
        self.assertIn("gradle/actions/wrapper-validation@", build)
        self.assertIn("actions/upload-pages-artifact@", build)
        deploy = "\n".join(found["deploy"])
        self.assertIn("build", needs(found["deploy"]))
        self.assertIn(
            "if: github.event_name != 'pull_request' && github.ref == 'refs/heads/main'", deploy
        )
        self.assertRegex(deploy, r"permissions:\n\s+pages: write\n\s+id-token: write\n")
        self.assertIn("name: github-pages", deploy)
        self.assertIn("actions/deploy-pages@", deploy)

    def test_the_sites_inputs_are_pinned(self):
        # The same sources build the same site next month: Antora, its extensions, Node.js,
        # the UI bundle and Mermaid each name an exact version.
        gradle = read_root("build.gradle")
        self.assertNotIn("'latest'", gradle)
        self.assertRegex(gradle, r"(?m)^    version = '\d+\.\d+\.\d+'$", "Antora is pinned")
        self.assertRegex(gradle, r"(?m)^node \{\n    version = '\d+\.\d+\.\d+'$", "Node.js")
        for package in ("@antora/lunr-extension", "@sntke/antora-mermaid-extension"):
            self.assertRegex(gradle, re.escape(f"'{package}': '") + r"\d+\.\d+\.\d+[\w.-]*'")
        playbook = read_root("antora-playbook.yml")
        self.assertNotIn("snapshot: true", playbook)
        self.assertRegex(
            playbook,
            r"url: https://github\.com/bovinemagnet/snowed-under-antora-ui-bundle/releases/"
            r"download/v\d+\.\d+\.\d+/ui-bundle\.zip\n",
        )
        self.assertRegex(playbook, r"mermaid@\d+\.\d+\.\d+/")

    def test_the_ui_overrides_follow_the_pinned_bundle(self):
        # The site's header and favicon show the app's icon through partials the playbook
        # supplies in place of the bundle's. Each is a copy of the bundle's own partial at the
        # pinned release, so a new release cannot be pinned without checking them against it.
        playbook = read_root("antora-playbook.yml")
        pinned = re.search(r"releases/download/(v\d+\.\d+\.\d+)/ui-bundle\.zip", playbook)
        self.assertIsNotNone(pinned)
        self.assertRegex(playbook, r"\n  supplemental_files: \./src/docs/supplemental-ui\n")
        ui = os.path.join(ROOT, "src", "docs", "supplemental-ui")
        for partial in ("header-content.hbs", "head-icons.hbs"):
            text = read_root(f"src/docs/supplemental-ui/partials/{partial}")
            copied = re.search(r"snowed-under-antora-ui-bundle (v\d+\.\d+\.\d+)", text)
            self.assertIsNotNone(copied, f"{partial} names the bundle release it was copied from")
            self.assertEqual(
                copied.group(1),
                pinned.group(1),
                f"{partial} was copied from {copied.group(1)}; compare it with "
                f"{pinned.group(1)}'s and update the release it names",
            )
            self.assertIn("img/adocfoundry", text, f"{partial} shows the app's icon")
        for image in ("favicon.ico", "adocfoundry-64.png"):
            self.assertTrue(os.path.isfile(os.path.join(ui, "img", image)), image)


if __name__ == "__main__":
    unittest.main()
