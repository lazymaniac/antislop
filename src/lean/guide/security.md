# Security review

It works like a code review, on the same screen, and asks two questions: is
there a weakness in the code, and is a dependency behind or unsafe? Set "Looks
for" to security, or to both. `/security-review` opens it for the whole project.

- S001 to S014: access rights, sign-in, injection, web pages, files, outgoing
  requests, parsing, secrets, cryptography, races, limits, memory, unsafe
  defaults and language models.
- Security audit: one agent follows data from outside, and secrets, through all
  files.
- D001: a dependency, tool or image behind its newest stable release.
- D002: one with a published advisory, or withdrawn or no longer maintained.
- D003: one that can change unnoticed, such as without a lock file.

It reads the manifests of Cargo, npm, pnpm, Yarn, Python, Go, Maven, Gradle,
Bundler, Composer, NuGet, Swift, Dart, Hex, container images and GitHub Actions.

## What leaves your computer

The names and versions of your dependencies go to their public registries and to
advisory databases such as osv.dev. The agents are told to send nothing else and
to leave out packages from private sources.

## Upgrades

Findings of D001 and D002 are marked from the start. "Create fix plan" in the
Fix tab brings them up to date: it takes the newest stable release, adapts your
code and runs your checks. Unmark what should stay. An upgrade that is not
possible yet is left, with the reason.

A review can overlook a weakness. It is no proof that the project is safe.
