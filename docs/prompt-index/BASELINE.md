# Baseline narzędzi — commit 6ea37009 („fix: p4”)

Dokument zamyka punkt startowy przed zadaniami, które będą redagować prompty
P06–P30 w [`spis-promptow.md`](spis-promptow.md) i załączniku
[`zalacznik-mcp-i-checki.md`](zalacznik-mcp-i-checki.md). Wszystkie polecenia
uruchomiono w worktree zadania „Baseline, worktree and index copy”;
jedyną różnicą wobec `main` są pliki w `docs/prompt-index/`, więc każda
poniższa awaria jest awarią istniejącą wcześniej (pre-existing) na czystym
`main`, a nie skutkiem tej zmiany.

## Kontekst pomiaru

| Pole | Wartość |
| --- | --- |
| Repozytorium / worktree | `.local/state/antislop/projects/fcd81498ab…/worktrees/baseline-worktree-and-index-copy-ae83f50ba…` |
| Gałąź | `antislop/baseline-worktree-and-index-copy-ae83f50ba22f7e9dd5046e25799034be5c942f31ace952b4899e94a5893ebc45` |
| Commit bazowy | `6ea37009d9f99adc95d96f123ac76303cf4f65f9` (`fix: p4`, ten sam commit co `fix-p4`) |
| Toolchain | `rustc 1.98.1 (48a229cea 2026-09-01)`, `cargo 1.98.1 (797e8a9bc 2026-08-05)`, rustup (`cargo.sh` dodaje `~/.cargo/bin` na początek `PATH`) |
| Runner testów | `python3 -B tests/support/run_test.py`, wstrzykiwany przez `cargo.sh` przez `--config` |
| Data pomiaru | 2026-12-05, 23:20–23:36 UTC |
| Logi surowe | `<ANTISLOP_STATE_ROOT>/task-state/e5cf47bf-93eb-4876-bdfe-6b1818984f14/g0/baseline-logs/` |
| Stan drzewa | `git status --porcelain -uall` → `?? docs/prompt-index/spis-promptow.md`, `?? docs/prompt-index/zalacznik-mcp-i-checki.md`; zero zmian w plikach śledzonych |

## Wyniki komend

| Polecenie | Wynik | Suma libtest / uwaga |
| --- | --- | --- |
| `cargo.sh fmt --check` | PASS | brak wyjścia, kod 0 (brak diffy formatowania) |
| `cargo.sh clippy --all-targets -- -D warnings` | PASS | kod 0, zero ostrzeżeń; cache `target/` ciepły (`Finished` w 0.84 s) |
| `cargo check` | PASS | kod 0; bez `--all-targets`, więc lib + bin (cele testowe kompiluje clippy `--all-targets`) |
| `cargo.sh test --test lean_core` | PASS | `29 passed; 0 failed; 0 ignored` w 14.50 s |
| `cargo.sh test --test lean_tui` | PASS | `119 passed; 0 failed; 0 ignored` w 7.36 s |
| `cargo.sh test --test lean_messages` | **FAIL** | `18 passed; 4 failed; 0 ignored` w 141.80 s, kod 101 |
| `cargo.sh test --test lean_messages -- --test-threads=1 <4 nazwy>` | **FAIL** | `0 passed; 4 failed; 18 filtered out` w 518.96 s, kod 101 |

Powtórka równoległa → szeregowa (`--test-threads=1`, inne targety nie
uruchamiane w tym samym czasie) daje te same cztery awarie, więc nie są to
efekty obciążenia maszyny ani wyścigu między testami.

## Awarie istniejące wcześniej (pre-existing)

Wszystkie cztery to przekroczenie limitu `wait_until` (120 s) w
`tests/common/mod.rs:13:9` (`assert!(Instant::now() < deadline, "{what}")`),
czyli test czeka na warunek, który nigdy nie zachodzi. Nie są to rozbieżne
asercje na wartościach.

1. `a_huge_answer_and_a_long_request_are_kept_whole`

   ```text
   thread 'a_huge_answer_and_a_long_request_are_kept_whole' panicked at tests/common/mod.rs:13:9:
   large response
   ```

2. `direct_reviewer_recheck_keeps_unchanged_dependents_and_rejection_recomputes_them`

   ```text
   thread 'direct_reviewer_recheck_keeps_unchanged_dependents_and_rejection_recomputes_them' panicked at tests/common/mod.rs:13:9:
   corrected recheck
   ```

3. `direct_worker_failure_remains_queued_and_is_never_consumed_by_a_receipt_turn`

   ```text
   thread 'direct_worker_failure_remains_queued_and_is_never_consumed_by_a_receipt_turn' panicked at tests/common/mod.rs:13:9:
   failed direct turn
   ```

4. `isolated_worker_can_ask_the_orchestrator_with_the_only_task_slot_occupied`

   ```text
   thread 'isolated_worker_can_ask_the_orchestrator_with_the_only_task_slot_occupied' panicked at tests/common/mod.rs:13:9:
   worker received live answer and passed independent review
   ```

Wyniki surowe (oba uruchomienia) pozostają w katalogu logów podanego powyżej:
`lean_messages.log` oraz `lean_messages_rerun.log`.

## Oczekiwania, które NIE potwierdziły się na tym commicie

Zadanie zakładało dodatkowo dwa awaryjne testy („multi-planning”, „focus”).
Na 6ea37009 oba są zielone:

- planowanie wielorundowe: `the_planner_revises_a_running_plan_after_an_orchestration_handoff`
  (target `lean_messages`) — **PASS**; pokrewny
  `planner_revises_the_accepted_plan_while_a_replacement_draft_was_sent_back`
  należy do targetu `lean_plan`, którego to zadanie nie wymagało i który nie
  był uruchamiany;
- fokus/nawigacja TUI: w targetach `lean_core`, `lean_tui` i `lean_messages`
  nie ma testu z `focus` w nazwie, a cały target `lean_tui` (119 testów,
  w tym testy `set_focus` / `background_focus`) kończy się `0 failed`.

Jeśli kolejny task ma naprawiać któryś z tych dwóch przypadków, potrzebuje
dokładnej nazwy testu lub komendy reprodukcji — na tej bazie nie da się ich
wskazać z logów.

## Weryfikacja kopiowania indeksów (kryterium C1)

Źródła zewnętrzne są tylko do odczytu i nie były modyfikowane:
`/private/tmp/antislop-prompty-b2b4133d/spis-promptow.md` oraz
`/private/tmp/antislop-prompty-b2b4133d/zalacznik-mcp-i-checki.md`.

```console
$ cmp /private/tmp/antislop-prompty-b2b4133d/spis-promptow.md docs/prompt-index/spis-promptow.md
$ cmp /private/tmp/antislop-prompty-b2b4133d/zalacznik-mcp-i-checki.md docs/prompt-index/zalacznik-mcp-i-checki.md
$ shasum -a 256 docs/prompt-index/*.md /private/tmp/antislop-prompty-b2b4133d/*.md
905cf63eadc459568046f251b34e8dd0516c1b0edef8881419af68d1306d59f3  docs/prompt-index/spis-promptow.md
57c9772ec76ef9a63983c77fc4f55e85aff08fb3064124b4c556055ec3ed8d77  docs/prompt-index/zalacznik-mcp-i-checki.md
905cf63eadc459568046f251b34e8dd0516c1b0edef8881419af68d1306d59f3  /private/tmp/antislop-prompty-b2b4133d/spis-promptow.md
57c9772ec76ef9a63983c77fc4f55e85aff08fb3064124b4c556055ec3ed8d77  /private/tmp/antislop-prompty-b2b4133d/zalacznik-mcp-i-checki.md
$ wc -l -c docs/prompt-index/*.md
    1960   98898 docs/prompt-index/spis-promptow.md
    3931  195724 docs/prompt-index/zalacznik-mcp-i-checki.md
```

Kopie są więc identyczne bajtowo z źródłami (`cmp` bez wyjścia, kody 0),
rozmiary się zgadzają.

## Zakres zmiany (kryterium C3)

Nowe pliki pozostają nieśledzone (`??`), więc `git diff --stat` jest pusty —
żaden plik śledzony (`src/`, `tests/`, `Cargo.*`) nie został ruszony.
Po zgłoszeniu zmian do indeksu (`git add -N docs/prompt-index/`, tylko
intent-to-add) diff obejmuje wyłącznie katalog `docs/prompt-index/`:

```console
$ git add -N docs/prompt-index/ && git diff --stat
 docs/prompt-index/spis-promptow.md          | 1960 +++++++++++++
 docs/prompt-index/zalacznik-mcp-i-checki.md | 3931 +++++++++++++++++++++++++++
 2 files changed, 5891 insertions(+)
```

(trzeci plik tego katalogu, `BASELINE.md`, dochodzi tą samą zmianą).

## Uwaga dla kolejnych zadań

W skopiowanych plikach zostały dwa linki bezwzględne do katalogu tymczasowego
`/private/tmp/antislop-prompty-b2b4133d/` — po jednym w każdym pliku:

- `spis-promptow.md:9` → link do załącznika,
- `zalacznik-mcp-i-checki.md:3` → link „Wróć do kolejki review”.

Po przekopiowaniu powinny wskazywać ścieżki względne w repo
(`zalacznik-mcp-i-checki.md` / `spis-promptow.md`). Świadomie nie zostały
poprawione w tym zadaniu, bo kryterium C1 wymaga identyczności bajtowej kopii
ze źródłem.
