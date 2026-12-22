"""Tells whether Sonora, which most crates here come from, has changed them: upstream.py [--say]

Prints what an issue about it would say. With --say it opens that issue, or adds the news to the one still
open, through `gh` (.github/workflows/sonora.yml runs it so once a week). It never changes a file: what is
worth having is tried on a branch and on a TV first, by a person.

UPSTREAM at the repository's top names the Sonora commit the crates stand at. Move it on when its changes are
taken over, or looked through and left."""
import json, os, re, subprocess, sys, tempfile

SONORA = "https://github.com/sonorahq/sonora"
TOP = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", ".."))
CRATES = ["logic", "lyric-sources", "lyrics", "music", "soloist", "sound", "spotify", "widevine"]
LABEL = "sonora"
MOST = 60    # commits named of one kind, so an issue stays readable (and under GitHub's limit)
KINDS = [("fix", "Fixes"), ("perf", "Faster"), ("feat", "Features"), ("", "The rest")]


def run(*command, **more):
    return subprocess.run(command, check=True, text=True, stdout=subprocess.PIPE, **more).stdout


def commits(repo, since):
    """What changed our crates after `since`, the oldest first: (hash, subject, crates)."""
    paths = [f"crates/{crate}" for crate in CRATES]
    log = run("git", "-C", repo, "log", "--reverse", "--no-merges", "--name-only", "--format=%x00%H%x01%s%x01",
              f"{since}..HEAD", "--", *paths)
    found = []
    for entry in log.split("\0")[1:]:
        commit, subject, files = entry.split("\1")
        touched = sorted({file.split("/")[1] for file in files.split() if file.startswith("crates/")})
        found.append((commit, subject, touched))
    return found


def listed(found):
    """The commits as Markdown, by kind. Without their pull requests' numbers, which would point at this
    repository's own, and as code, so no name in them notifies anyone."""
    out = []
    left = found
    for kind, title in KINDS:
        these = [c for c in left if re.match(kind + r"[(:!]", c[1])] if kind else left
        left = [c for c in left if c not in these]
        if not these:
            continue
        out.append(f"### {title} ({len(these)})\n")
        for commit, subject, touched in these[-MOST:]:
            subject = re.sub(r"\s*\(#\d+\)", "", subject).replace("`", "'")
            out.append(f"- `{subject}` · {', '.join(touched)} · [{commit[:8]}]({SONORA}/commit/{commit})")
        if len(these) > MOST:
            out.append(f"- and {len(these) - MOST} older ones")
        out.append("")
    return "\n".join(out)


def count(found):
    return "1 commit" if len(found) == 1 else f"{len(found)} commits"


def main():
    base = open(os.path.join(TOP, "UPSTREAM")).read().split()[0]
    say = "--say" in sys.argv[1:]
    issue = None
    if say:
        run("gh", "label", "create", LABEL, "--force", "--description", "Changes in Sonora to look at", "--color", "6e3bdb")
        issues = json.loads(run("gh", "issue", "list", "--label", LABEL, "--state", "all", "--limit", "1",
                                "--json", "number,state,body"))
        issue = issues[0] if issues else None
    # up to where the last issue told of them, unless UPSTREAM has moved past that
    told = re.search(r"<!-- told: (\w{40}) -->", issue["body"]) if issue else None

    with tempfile.TemporaryDirectory() as folder:
        repo = os.path.join(folder, "sonora")
        run("git", "clone", "--quiet", "--filter=blob:none", "--no-checkout", "--single-branch", SONORA, repo)
        head = run("git", "-C", repo, "rev-parse", "HEAD").strip()
        waiting = commits(repo, base)
        known = {c[0] for c in waiting}
        news = waiting
        # a commit Sonora no longer has says nothing about what came after it
        if told and subprocess.run(["git", "-C", repo, "merge-base", "--is-ancestor", told.group(1), "HEAD"],
                                   stderr=subprocess.DEVNULL).returncode == 0:
            news = commits(repo, told.group(1))
        news = [c for c in news if c[0] in known]
    if not news:
        print("nothing new in Sonora for these crates")
        return

    head_line = f"Sonora has {count(waiting)} for the crates Mareea takes from it, since [`{base[:8]}`]({SONORA}/commit/{base})."
    how = ("Nothing was changed here. What is worth having goes on a branch and is tried on a TV before `main`. "
           f"[Everything between the two]({SONORA}/compare/{base[:12]}...{head[:12]}). Once looked through, put the last commit "
           "in `UPSTREAM` and close this.")
    body = f"{head_line}\n\n{how}\n\n{listed(waiting)}\n<!-- told: {head} -->\n"
    if not say:
        print(body)
    elif issue and issue["state"] == "OPEN":
        number = str(issue["number"])
        run("gh", "issue", "edit", number, "--body-file", "-", input=body)
        run("gh", "issue", "comment", number, "--body-file", "-", input=f"{count(news)} more in Sonora:\n\n{listed(news)}")
        print(f"added {count(news)} to issue {number}")
    else:
        print(run("gh", "issue", "create", "--title", f"Sonora: {count(waiting)} to look at", "--label", LABEL,
                  "--body-file", "-", input=body))


main()
