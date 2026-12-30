"""Prepare as agent. Only the owner runs the private terminal workflow."""
import argparse
import json
import os
from pathlib import Path
import re
import shlex
import subprocess as sp
import sys
import socket

NAME = r"[a-z0-9]+(?:-[a-z0-9]+)*"
TEAM = r"[0-9a-f]{16}"


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def identity(value):
    name = value.lower()
    require(len(name) <= 32 and re.fullmatch(NAME, name) and
            name not in {"all", "team", "hub", "channel"}, "Invalid Harness name: " + value)
    return name


def validate(p):
    for key in ("org", "host", "endpoint"):
        require(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9.-]*" +
                             (r"(?::[0-9]{1,5})?" if key == "endpoint" else ""), p[key]),
                "Invalid " + key)
    require(0 < int(p["endpoint"].partition(":")[2] or 11010) <= 65535, "Invalid port")
    for key in ("root", "binary"):
        require(all(re.fullmatch(r"[.A-Za-z0-9_-]+", part) and part not in (".", "..")
                    for part in p[key].split("/")), "Unsafe remote path")
    names = [identity(x) for x in [p["owner"], *p["members"]]]
    require(len(names) == len(set(names)), "Duplicate team identity")


def confirm(question):
    while True:
        choice = input(question + " 回车确认，输入 n 取消 [Y/n] ").strip().lower()
        if choice in ("", "y", "yes"):
            return
        if choice in ("n", "no"):
            raise SystemExit("已取消")


def receive_claim(lines):
    # Native confirmation still reads the owner's tty. Keep the resulting
    # one-time claim in this process, out of terminal scrollback and logs.
    token = None
    for line in lines:
        if "harness-team:" in line:
            match = re.fullmatch(r"harness team join (harness-team:[A-Za-z0-9_-]+)", line.strip())
            if match:
                token = match.group(1)
        else:
            print(line, end="", flush=True)
    return token


def ssh_args(p):
    cmd = ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=30"]
    if p["direct_ssh"]:
        cmd += ["-o", "ProxyJump=none"]
    return cmd


def remote(p, action, interactive=False):
    cmd = ssh_args(p)
    prefix = ('set -e; export HARNESS_HOME="$HOME/{root}"; '
              'bin="$HOME/{binary}"; ').format(**p)
    cmd += ["-t" if interactive else "-T", p["host"], prefix + action]
    if interactive:
        with sp.Popen(cmd, stdout=sp.PIPE, text=True) as proc:
            token = receive_claim(proc.stdout)
            require(proc.wait() == 0, "服务器启动失败，请检查上方提示。")
            require(token, "未收到认领码。请核对该服务器是否已有负责人。")
            return token
    else:
        return sp.check_output(cmd, text=True, stdin=sp.DEVNULL, timeout=60).strip()


def inspect(p):
    validate(p)
    sp.run(["harness", "team", "join", "--help"], stdout=sp.DEVNULL, check=True)
    result = sp.run(["harness", "team", "status"], text=True, capture_output=True)
    local = re.search(r"^@(\S+) in team (" + TEAM + r")$", result.stdout, re.M)
    if not local:
        require(result.returncode and "this engineer is in no team:" in result.stderr + result.stdout,
                "Cannot verify local membership. Check harness team status.")
    hub = remote(p, '''"$bin" team server --help >/dev/null
test -f "$HARNESS_HOME/engineers/default/engineer.toml"
file="$HARNESS_HOME/engineers/default/team/hub/hub.json"
if test -f "$file"; then
  python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["team"])' "$file"
else
  echo absent
fi''')
    require(hub == "absent" or re.fullmatch(TEAM, hub), "Unexpected remote status")
    if local:
        require(local.groups() == (identity(p["owner"]), hub), "Local identity or team mismatch")
    print("团队服务：", hub if hub != "absent" else "尚未创建", "　负责人：", "已加入" if local else "未加入", "　邀请名单：", len(p["members"]), "人")
    return hub, bool(local)


def write(path, data, mode=0o600):
    with os.fdopen(os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, mode), "w") as f:
        f.write(data)


def prepare(args):
    p = vars(args).copy()
    plan = p.pop("plan").absolute()
    p.pop("action")
    if p.pop("github"):
        require(re.fullmatch(NAME, p["org"].lower()), "Invalid organization")
        users = sp.check_output(["gh", "api", "--paginate", "orgs/" + p["org"] + "/members",
                                 "--jq", ".[].login"], text=True).splitlines()
        require(p["owner"].lower() in map(str.lower, users), "Owner missing from roster")
        p["members"] = [x for x in users if x.lower() != p["owner"].lower()]
    inspect(p)
    plan.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    launcher = plan.with_suffix(".command")
    require(plan != launcher and not launcher.exists(), "Choose a new plan name")
    write(plan, json.dumps(p, indent=2))
    command = shlex.join([sys.executable, str(Path(__file__).resolve()), "owner", str(plan)])
    write(launcher, "#!/bin/bash\necho '正在启动 Harness Team…'\nexport PATH=/opt/homebrew/bin:/usr/local/bin:$HOME/.local/bin:$PATH\nexec " + command + "\n", 0o700)
    print(launcher)


def progress(label):
    if progress.path:
        progress.path.write_text(label + "\n")


progress.path = None


def step(number, title):
    progress(title)
    print(f"\n  {number}/4  {title}", flush=True)


def endpoint(p):
    host, _, port = p["endpoint"].partition(":")
    return host, int(port or 11010)


def probe(p):
    host, port = endpoint(p)
    try:
        with socket.create_connection((host, port), timeout=6):
            return True
    except OSError as exc:
        reason = ("域名解析失败" if isinstance(exc, socket.gaierror) else
                  "连接被拒绝" if isinstance(exc, ConnectionRefusedError) else
                  "连接超时" if isinstance(exc, (socket.timeout, TimeoutError)) else str(exc))
        print(f"  ×  {host}:{port} · {reason}。尚未验证认领码。", flush=True)
        return False


def network(p):
    host, port = endpoint(p)
    print(f"     正在连接 {host}:{port}，约需 6 秒…", flush=True)
    while not probe(p):
        print("     团队配置已保留。请检查服务器监听、防火墙及云安全组。")
        answer = input("     回车重试  ·  f 检查服务器防火墙  ·  q 稍后继续  ").strip().lower()
        if answer == "q":
            raise SystemExit("已暂停。重新打开安装器即可继续。")
        if answer == "f":
            print(f"     在 {p['host']} 查看 UFW。若要求 sudo 密码，请在 SSH 终端输入，输入时不显示。")
            # The remote terminal owns both sudo and the explicit rule change.
            script = f"""set -e
command -v ufw >/dev/null || test -x /usr/sbin/ufw || {{ echo '该服务器未安装 UFW。'; exit 1; }}
rules=$(sudo ufw status verbose)
printf '%s\n' "$rules" | grep -E '^(Status|Default):|(^|[[:space:]]){port}(/tcp)?[[:space:]]' || true
printf '%s' '允许所有 IPv4 地址连接团队端口 TCP {port}？仅在确认需放行时输入 allow，回车不修改：'
read -r answer
if [ "$answer" = allow ]; then
  sudo ufw allow proto tcp from 0.0.0.0/0 to any port {port} comment 'Harness team'
fi"""
            result = sp.run(ssh_args(p) + ["-t", p["host"], script])
            if result.returncode:
                print(f"     无法完成检查。请让服务器管理员核对 TCP {port} 入站规则。")
    print("  ✓  团队端口可达，继续验证身份。", flush=True)


def owner(p, plan):
    require(sys.stdin.isatty() and sys.stdout.isatty(), "请从本人终端打开安装器。")
    validate(p)
    print(f"\n  Harness Team  /  {p['org']}\n  {p['owner']}  ·  {p['host']}  ·  {len(p['members'])} 位受邀人", flush=True)
    step(1, "核对本机和服务器")
    hub, joined = inspect(p)
    step(2, "连接团队服务")
    if hub != "absent" and not joined:
        network(p)
    if not joined:
        if hub == "absent":
            confirm(f"要在 {p['host']} 上为 {p['org']} 启动团队服务吗？")
        print("正在获取认领码，无需复制。", flush=True)
        token = remote(p, '"$bin" team server ' + p["endpoint"] + " --owner " +
                       identity(p["owner"]) + " --org " + p["org"], True)
        if hub == "absent":
            network(p)
        step(3, "认领负责人身份")
        print("已收到认领码。请核对下方团队、用户名和服务器地址，看到 [Y/n] 时直接回车。", flush=True)
        require(sp.call(["harness", "team", "join", token]) == 0, "加入未完成。请查看上方 Harness 的具体错误，重新打开安装器即可续接。")
        hub, joined = inspect(p)
    else:
        step(3, "已加入，跳过认领")
    state = sp.check_output(["harness", "team", "status"], text=True)
    require(joined, "本机尚未加入当前团队。")
    step(4, "准备邀请")
    print(f"已加入团队 {hub}。以下 {len(p['members'])} 个账号将各生成一份私密邀请文件：", *p["members"])
    confirm("向服务器申请以上成员的邀请？文件将仅保存在本机。")
    folder = plan.parent / hub
    folder.mkdir(mode=0o700, exist_ok=True)
    require(not folder.is_symlink() and folder.stat().st_mode & 0o077 == 0, "Private folder required")
    for login in p["members"]:
        name = identity(login)
        path = folder / (login + ".txt")
        if path.exists() or re.search(r"@" + name + r"\b(?!-)", state):
            print("已跳过", login)
            continue
        progress("正在签发 " + login)
        print("正在向服务器申请", login, flush=True)
        try:
            msg = sp.check_output(["harness", "team", "invite", name, "--org", p["org"]], text=True)
        except sp.CalledProcessError:
            progress("签发失败 " + login)
            print("服务器未确认签发。已保留此前的邀请，重试将跳过已生成的文件。", flush=True)
            raise
        invite = re.search(r"harness-team:[A-Za-z0-9_-]+", msg)
        require(invite, "Unexpected invitation response")
        write(path, f"""仅限 {login}，24 小时内有效一次。
复制给 agent：请帮我配置 {p['org']} 的 Harness，保留已有身份，缺少 CLI 时安装官方版本。检查 team status，已入队就停止。否则提醒我在私人终端执行单独收到的加入命令，核对团队 {hub} 和服务器 {p['endpoint']}。不要读取邀请码。完成后指导我确认 server: reached。

仅限本人终端执行，请勿转发或复制给 agent：
harness team join {invite.group()}
""")
        print("已生成", login)
    print(f"\n  ✓  邀请文件已保存到 {folder}。请逐人私发，有效期 24 小时。")
    if sys.platform == "darwin":
        sp.run(["open", folder], check=True)


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="action", required=True)
    create = sub.add_parser("prepare")
    for key in ("org", "owner", "host", "endpoint", "root", "binary"):
        create.add_argument("--" + key, required=True)
    create.add_argument("--plan", type=Path, required=True)
    create.add_argument("--direct-ssh", action="store_true")
    group = create.add_mutually_exclusive_group(required=True)
    group.add_argument("--github", action="store_true")
    group.add_argument("--members", nargs="+")
    for cmd in ("check", "owner"):
        sub.add_parser(cmd).add_argument("plan", type=Path)
    args = parser.parse_args()
    if args.action == "prepare":
        return prepare(args)
    p = json.loads(args.plan.read_text())
    if args.action == "owner":
        import fcntl
        lock = args.plan.with_suffix(".lock").open("a")
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            sys.exit("安装器已在另一个窗口运行，请回到那个窗口继续。")
        progress.path = args.plan.with_suffix(".progress")
        while True:
            try:
                owner(p, args.plan)
                progress("完成")
                return
            except (sp.SubprocessError, OSError) as exc:
                progress("连接异常 " + type(exc).__name__)
                print("连接未完成。已保留配置。")
                confirm("重新连接？")
            except SystemExit as exc:
                progress("停止：" + str(exc))
                raise
    hub, _ = inspect(p)
    if hub != "absent":
        print("Private files:", sum((args.plan.parent / hub / (x + ".txt")).is_file()
                                    for x in p["members"]))


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit("已暂停。重新打开安装器即可继续。")
    except (sp.SubprocessError, OSError) as exc:
        sys.exit(f"操作未完成（{type(exc).__name__}）。请检查 SSH 连接和 Harness 安装，重新打开即可重试。")
