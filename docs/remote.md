# Remote computers

Nearby computers and servers are separate sections. Nearby computers need no
address. A computer signed in on the same account announces a signed beacon
on the LAN (UDP `18766`) and shows up under the name the account site has for
it. The signature has to match the key that computer published with its hello.
The first use then connects with no allow prompt. The account id in a clear
beacon is not proof.

Other accounts stay hidden until this computer's switch is on. That switch
also announces the computer's name. The first use waits for 允许 on that
computer; later uses are trusted. The file service for this path listens on
TCP `18767` and only accepts a peer after that allow, or after the same-account
proof. The loopback service on `127.0.0.1:18765` is unchanged.

Servers that do not have the app still use the address form below.

## SSH hosts

Two modes share the same host registry under `…/agent-doctor/remote/`.

## Linked client (Paseo-style)

When the other computer is running Agent Doctor, this computer opens an SSH
local-forward to its loopback client service (`127.0.0.1:18765`) and can:

- Connect / disconnect with plain status (“computer unreachable” vs “app not open”)
- List and register projects on that computer
- Browse / read / write project files
- Run workspace doctor + tidy on that computer

The desktop app starts the loopback service automatically. That port stays on
localhost. Same-network use goes through the LAN port above; a server without
the app is still reached by SSH.

## Same account, other networks

Computers on one account already tell the site their name. 分享到外网 stays off
until that computer turns it on. While it is on, the site remembers the public
address it sees on the connection, plus the SSH user and public key. Files and
chat do not pass through the site.

The other computer uses the LAN beacon when that beacon names the same account
computer. Otherwise it opens SSH to the published public address, port 22, and
forwards to the loopback client on `127.0.0.1:18765`. The app does not open the
home router. If port 22 is not forwarded, the address is visible and the
connection still fails. A changed public address is reported again on the next
hello. The client port stays on loopback.

Asking agents on the remote computer streams over the same tunnel: events and
permission cards appear on this computer; the agent process runs on the other
one. Projects show a host badge in the sidebar.

## Agentless doctor

Diagnose **project + Agent runtime health on a remote VPS** over SSH when that
machine has **no** Agent Doctor installed.  
This is **not** a remote Provider switcher (unlike SSH-oriented config sync tools).

## Boundaries (agentless)

| In scope | Out of scope |
|----------|--------------|
| Read-only `remote doctor` | Remote writes / `repair --apply` (use linked client for tidy) |
| One-time password → auto ed25519 key bootstrap | Persisting the password (never written) |
| OpenSSH BatchMode key auth thereafter | `sshpass` / interactive password doctor |
| Binary, config parse, gateway field, project traces | Provider preset push/pull |
| Local registry of hosts/projects | Installing `agent-doctor` on the VPS |

**Agentless** means the VPS does **not** need Agent Doctor installed. The local CLI drives checks via `ssh` (`run` / `cat` / `test`).

## Prerequisites

1. OpenSSH client on your machine (`ssh` / `ssh-keygen` on `PATH`).
2. For the **main path**: the VPS must allow **password authentication once** so Agent Doctor can install a public key. After bootstrap, only key auth is used (`BatchMode`; no password prompts).
3. For the **advanced path**: an existing `Host` alias in `~/.ssh/config` that already connects without a password (`ssh-agent` / keys / `ProxyJump`).

## Quick start (main path — bootstrap)

```bash
# Prefer env so the password does not land in shell history
export AD_SSH_PASSWORD='…'
agent-doctor remote host bootstrap prod-vps \
  --host 1.2.3.4 --user ubuntu --port 22 \
  --password-env AD_SSH_PASSWORD
unset AD_SSH_PASSWORD

# Register a project path on that host
agent-doctor remote project add prod-vps api --path /srv/api
# optional: --runtime hermes --runtime openclaw

# Read-only remote doctor (uses local ed25519 key)
agent-doctor remote doctor prod-vps/api
agent-doctor remote doctor prod-vps/api --json
agent-doctor remote doctor prod-vps/api --runtime hermes
```

What bootstrap does:

1. Generates `ed25519` under `…/agent-doctor/remote/keys/<id>` (Unix mode `0600`, empty passphrase).
2. Connects **once** with the password (OpenSSH + temporary `SSH_ASKPASS`; password never written to disk registry/secrets).
3. Appends the public key to remote `~/.ssh/authorized_keys`.
4. Verifies `ssh -i … -o BatchMode=yes true`.
5. Writes `hosts.yaml` with `hostname` / `user` / `port` / `identity_file`.

## Advanced path — existing SSH Host alias

```bash
agent-doctor remote host add prod-vps --ssh-config-host prod-vps
# Verify beforehand: ssh prod-vps true
```

`host list` labels entries as `managed` (bootstrap) or `legacy` (config Host).

## Registry layout

Via `dirs::config_dir()`:

- `…/agent-doctor/remote/hosts.yaml`
- Managed keys: `…/agent-doctor/remote/keys/<host_id>` (+ `.pub`)
- Reports: `…/agent-doctor/remote/reports/<host>/<project>/<ts>.json`

Password is **never** stored in yaml or the secrets store. Removing a host also deletes its managed key pair when present.

## What is checked

Per target runtime (default: openclaw, hermes, claude-code, codex):

1. SSH connectivity + remote `$HOME`
2. Project path is a directory + `pwd`
3. Binary on remote `PATH` + `--version`
4. Known config files under remote home — fetch + parse locally; record gateway/base_url (masked)
5. Light project traces (e.g. `.claude/`, `.mcp.json`, `.codex`)

## Desktop

「工作区」Tab 内有 **远程 VPS** 区块：主表单为「开通远程主机」（地址 / 用户 / 端口 / 一次性密码）；折叠项「已有 SSH Host 别名」保留高级入口。与 CLI 共用同一 `hosts.yaml`。密码仅本次 IPC，不落盘。

## Next (not in this release)

- `remote repair` preview / apply + remote backup
- Migrate local `probe` onto `ExecBackend` (drop parallel checks)
- `remote workspace` isolation
- Optional remote helper binary for heavier ops
- OS Keychain for managed private keys (today: local file + `0600`)
