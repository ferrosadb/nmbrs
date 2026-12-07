# SRD-119 — User preferences: `~/.config/nmbrs/preferences.yaml`

**Status:** DRAFT 2026-12-07. Nothing here is built.
**Owner:** runtime / CLI
**Extends:** [SRD-04](04_umbrella_options.md) Rule 7 (every flag has
an `NMBRS_` env var)

---

## Why

An operator who always wants the same session retention, log level
or readout has two ways to say so today: type the flag on every
command, or export `NMBRS_…` variables from a shell profile. The
profile works, but it is per shell, invisible to a second terminal
or a service unit, and nothing in a session says a value came from
it. A preferences file is the same standing choice written once,
where nmbrs can find it and say that it used it.

## 1. Axioms

- **P1 — A preference is a flag's default, nothing else.** Whatever
  can be written in the file can be written as a flag on the command
  line, under the same name, with the same meaning. The file adds no
  setting of its own.
- **P2 — A workload's results do not depend on whose machine it ran
  on.** Workload params (`cycles=`, `sysmon=`, a workload's own
  `params:`) cannot be set in the file. What a run measures is said
  by the workload and the command line; a file on one host that
  quietly changed it would make two operators' runs of one command
  differ with nothing in the command to show why.
- **P3 — Nothing from the file is applied silently.** Every value a
  command takes from the file is logged with the file's path.
- **P4 — A file that cannot be honored stops the command.** An
  unreadable file, a malformed one, a key that is not a flag, a value
  the flag refuses: each is an error that names the file and the key. An input is
  acted on or refused, never dropped.

## 2. Where the file is

In order, the first that applies:

1. `--preferences <path>` or `NMBRS_PREFERENCES=<path>` (both set is
   the error SRD-04 Rule 7 already makes it). The value `off` reads
   no file.
2. `$XDG_CONFIG_HOME/nmbrs/preferences.yaml` when `XDG_CONFIG_HOME`
   is set.
3. `$HOME/.config/nmbrs/preferences.yaml`.

A file named by (1) that is not there is an error. The file of (2)
or (3) not being there is the ordinary case and says nothing.

## 3. What the file holds

A YAML mapping from a flag's name, without its leading dashes, to
the value the flag would be given:

```yaml
# ~/.config/nmbrs/preferences.yaml
session-keep: 20
session-shelflife: 2w
log-display-level: info
strict: true
```

- The key is the flag's one name (`session-keep`), not its env
  spelling and not an underscore variant. An umbrella flag is
  written as on the command line: `session: keep:20,shelflife:2w`.
- The value is a scalar, read as the text the flag would receive.
  A boolean flag takes `true` or `false`.
- A key that is no flag is an error that lists the nearest flag
  names. A key that is a workload param says so and cites P2.
- A flag that names one run and not a standing choice cannot be
  preferred, and is refused by name: `session-path`, `session-name`,
  `preferences` itself. Each flag's definition says which kind it is;
  the default for a new flag is that it cannot be preferred until
  its definition says it can.

## 4. Precedence

For each flag, the first that is present:

1. the flag on the command line, or its `NMBRS_` variable (both is
   still an error);
2. the preferences file;
3. the flag's built-in default.

The file never conflicts with the command line or the environment:
it is a default, and a default is what gets overridden.

## 5. What a session records

- At INFO in `session.log`, one line per value taken from the file:
  `preferences: session-keep=20 (from /home/u/.config/nmbrs/preferences.yaml)`.
- At DEBUG, one line per file value that the command line or the
  environment overrode.
- The session's recorded invocation holds the resolved value of
  every flag and where each came from (`flag`, `env`, `preferences`,
  `default`), so a later reader of the session does not need the
  file.

## 6. Commands

```
nmbrs preferences path     # the file that would be read, and whether it is there
nmbrs preferences show     # each flag: its value now and where it comes from
nmbrs preferences check    # read the file and report what §3 would refuse
```

There is no `set`: the file is the user's, edited by the user.

## 7. Tests

The test harness already runs `nmbrs` with `HOME=/nonexistent`, so
no test reads a developer's file. It also sets
`NMBRS_PREFERENCES=off`, so a test that sets `HOME` for another
reason is covered too. Tests of this feature name their file with
`--preferences`.

## 8. Where it goes

`nmbrs_runtime::session::resolve_flag` is the one place a flag's
value is resolved from the command line and the environment. The
file is its third source. No flag site reads the file itself.

## 9. Open

- **The flag inventory.** Which of today's flags are standing
  choices and which name one run has to be decided flag by flag
  before this is built; §3 gives the rule and three certain cases.
- **A project file.** A `./.nmbrs/preferences.yaml` beside a
  workload would need its own answer to P2 and to "which wins". Not
  proposed.
- **Flags not yet on `resolve_flag`.** A flag read some other way
  gets neither an env variable nor a preference until it is moved.
