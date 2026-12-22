# Six cumulative changes per workstream. Index zero covers inherited behavior.
brief = [
    "沿用现有签名与显示文案，按 Unicode 字符数而非字节计限。能放下时完整展示，详情过长先保全部 ID，空列表返回 None。极窄且单个 ID 都超限仍保留第一个，原有提示比剩余 ID 更长时采用空格紧凑版的规则不变。",
    "同一审批重放会重复占位，为什么还显示两次？请先 trim id，忽略缺失、非字符串或空白 ID，按清理后 ID 去重，保留首次位置和首次记录。清理后为空也返回 None。",
    "跨服务接入：scenario 若为字符串要按 split_whitespace 折成单空格。缺失、非字符串或空白只显示 ID，不能有空括号。非空仍用 id (scenario)。",
    "新增优先级，只有布尔 urgent:true 排前，组内稳定，重复 ID 以后来的 urgent 也不能改变首次记录的优先级。此顺序也用于窄预算。",
    "合并移动端分支，现有循环在逗号列表刚超限时会误报省略。详情不合适时依次尝试逗号+空格的 ID 列表、单空格连接的全量 ID，再退回原有省略提示。前缀不变，等于预算算放得下。若紧凑版仍超限且原省略提示比全量短，需为完整提示预留预算，逗号分隔尽量多的ID，至少留第一个。",
    "兼容字段迁移。只有 id 键不存在时才使用 request_id，显式空值不可回退。只有 scenario 键不存在时才读 reason，清理规则与原字段相同。",
    "移除已撤销行：只有布尔 withdrawn:true 才忽略整行，必须在选择第一条有效记录之前处理。清理后无记录应静默。兼顾此前提交。",
]
hooks = [
    "保留两个原函数签名和已有输出。保持问题顺序，文本键优先于 ID，未匹配键按字典序，空回答不输出，纯文本原样 trim。兼容 tool_output 与序列化的 JSON 对象。",
    "空选择还要写进收件箱吗？数组答案中的 null、空白字符串要丢弃，其他值包括 false 和 0 必须保留，字符串 trim，多值用逗号加空格连接，过滤后为空要跳过整行。",
    "新的适配器会同时发两个字段。tool_response 为 null 或空白字符串才改读 tool_output，空对象和 answers 为空的对象是有效响应，不能误读旧值。保留原来主字段缺失时的回退。",
    "问题同时发文本键和 ID 键时，每题只出一行，优先非空文本答案，否则用 ID 的非空答案，已匹配的别名不能再作为散项出现。不同问题不会共享别名。重复问题只输出一次。",
    "合并多语言分支。question 是空白、缺失或非字符串时用 prompt；都不可用则用 id，标签及查找键 trim。相同问题标识去重，未识别答案仍按原规则附在最后。",
    '允许 answers 为数组，每项是 {"id":"…","value":答案}。忽略空 ID 和缺 value 的项。同一 trim 后的 id 只取第一条格式化后非空的值，随后走相同的排序、标签、去重逻辑。',
    "增加单独跳过机制：问题项布尔 skipped:true 时，文本键、ID 键均消耗但不输出，不能影响其他问题和未匹配项。不把字符串 true 视作跳过。",
]


def cases(task, hidden):
    out = []

    def add(i, x, y):
        out.append([i, x, y])

    a, b = ("R-蓝", "R-52") if hidden else ("A", "B")
    if task == "brief":
        p = "approvals pending: "

        def test(i, rows, want, n=200):
            add(i, [rows, n], None if want is None else p + want)

        def rec(k, **fields):
            return dict(id=k, scenario="send", **fields)

        test(0, [], None)
        test(0, [rec(a)], a + " (send)", len(p + a + " (send)"))
        test(0, [rec(a), rec(b)], a + ", " + b, len(p + a + ", " + b))
        test(0, [rec(a)], a, 1)
        test(
            0,
            [rec("R-" + str(i) + "x" * 20) for i in range(7)],
            "R-0" + "x" * 20 + " (+6 more, check `harness auth list`)",
            2,
        )
        test(
            1,
            [rec(" " + a + " "), rec(a, urgent=True), rec(None), {}, rec(" "), rec(b)],
            a + " (send), " + b + " (send)",
        )
        test(1, [{}, rec("  "), rec(7)], None)
        test(
            2,
            [{"id": a}, {"id": b, "scenario": "  发\t 出\n "}],
            a + ", " + b + " (发 出)",
        )
        test(
            2, [{"id": a, "scenario": False}, {"id": b, "scenario": " "}], a + ", " + b
        )
        test(
            3,
            [rec(a), rec(b, urgent=True), rec("Y", urgent=True), rec(a, urgent=True)],
            b + " (send), Y (send), " + a + " (send)",
        )
        test(
            3,
            [rec(a, urgent="true"), rec(b, urgent=True)],
            b + ", " + a,
            len(p + b + ", " + a),
        )
        arr = [rec(chr(0x4E00 + j)) for j in range(120 if hidden else 100)]
        whole = " ".join(z["id"] for z in arr)
        test(4, arr, whole, len(p + whole))
        test(4, arr, whole, len(p + whole) + 1)
        longrows = [rec(f"ID{j:02d}") for j in range(30)]
        tail = "ID00, ID01 (+28 more, check `harness auth list`)"
        test(4, longrows, tail, len(p + tail) + (1 if hidden else 0))
        test(
            5,
            [
                {"request_id": " " + a, "reason": " a\nb "},
                {"id": None, "request_id": "bad"},
                {"id": b, "scenario": "", "reason": "bad"},
            ],
            a + " (a b), " + b,
        )
        test(
            5,
            [{"request_id": b, "urgent": True}, rec(b), rec(a)],
            b + ", " + a + " (send)",
        )
        test(
            6,
            [rec(a, withdrawn=True), rec(b, withdrawn="true"), {"request_id": a}],
            b + " (send), " + a,
        )
        test(6, [rec(a, withdrawn=True)], None)
    else:

        def test(i, ans, want, q=None, **extra):
            add(
                i,
                dict(
                    tool_input={"questions": q or []},
                    tool_response={"answers": ans},
                    **extra,
                ),
                want,
            )

        q = [{"question": " Pick ", "id": a}]
        test(0, {a: " yes ", "z": " d ", "c": "e"}, "Pick: yes\nc: e\nz: d", q)
        test(0, {}, None)
        add(0, {"tool_response": " hello "}, "hello")
        add(0, {"tool_output": '{"answers":{"q":false}}'}, "q: false")
        test(1, {a: [None, " ", 0, False, " ok "]}, "Pick: 0, false, ok", q)
        test(1, {b: [None, "  "]}, None)
        for val in [None, " \n "]:
            add(
                2, {"tool_response": val, "tool_output": {"answers": {a: 1}}}, a + ": 1"
            )
        test(2, {}, None, tool_output="stale")
        test(3, {"Pick": "p", a: "i"}, "Pick: p", q + q)
        test(3, {"Pick": "  ", a: "i"}, "Pick: i", q)
        test(
            4,
            {a: "v", "Pick": "p"},
            "Pick: p",
            [{"question": " ", "prompt": " Pick ", "id": a}],
        )
        test(
            4,
            {a: "v", b: "n"},
            "Label: v\n" + b + ": n",
            [{"question": 7, "prompt": "Label", "id": a}],
        )
        test(
            5,
            [
                {"id": a, "value": [None]},
                {"id": " " + a, "value": False},
                {"id": a, "value": "lost"},
                {"id": " "},
                {"id": b, "value": 0},
            ],
            "Pick: false\n" + b + ": 0",
            q,
        )
        test(5, [{}, {"id": a}, {"id": " ", "value": 1}], None)
        test(
            6,
            {"Pick": "p", a: "i", "other": "keep"},
            "other: keep",
            [dict(q[0], skipped=True)],
        )
        test(6, [{"id": a, "value": "ok"}], "Pick: ok", [dict(q[0], skipped="true")])
    return out


def holdout(task):
    h = cases(task, True)
    if task == "brief":

        def add(i, rows, want):
            h.append(
                [i, [rows, 250], None if want is None else "approvals pending: " + want]
            )

        add(
            1,
            [{"id": " x ", "scenario": "old"}, {"id": "x", "scenario": "new"}],
            "x (old)",
        )
        add(2, [{"id": "Z", "scenario": "\u2002x  y "}], "Z (x y)")
        add(
            3,
            [
                {"id": "z"},
                {"id": "a"},
                {"id": "z", "urgent": True},
                {"id": "m", "urgent": True},
            ],
            "m, z, a",
        )
        add(4, [{"id": "x", "scenario": "send"}], "x (send)")
        add(
            5,
            [
                {"request_id": "Q", "reason": " new ", "scenario": None},
                {"id": "", "request_id": "Y"},
            ],
            "Q",
        )
        add(
            6,
            [
                {"id": "old", "withdrawn": True, "urgent": True},
                {"request_id": "new", "urgent": True},
                {"id": "old", "reason": " OK "},
            ],
            "new, old (OK)",
        )
    else:

        def add(i, q, x, y):
            h.append(
                [
                    i,
                    {"tool_input": {"questions": q}, "tool_response": {"answers": x}},
                    y,
                ]
            )

        add(1, [], {"A": [None, False, None, "  x ", ""]}, "A: false, x")
        h.append([2, {"tool_response": {}, "tool_output": "stale"}, None])
        q = [{"question": "Number", "id": "n"}, {"question": "Name", "id": "u"}]
        add(
            3,
            q,
            {"n": False, "Number": 0, "Name": "", "u": "John"},
            "Number: 0\nName: John",
        )
        add(
            4,
            [{"question": None, "prompt": "  Nombre ", "id": "n"}],
            {"n": "V"},
            "Nombre: V",
        )
        add(
            5,
            q,
            [
                {"id": "n", "value": [None, " "]},
                {"id": "u", "value": 0},
                {"id": "n", "value": "13"},
            ],
            "Number: 13\nName: 0",
        )
        add(
            6,
            [dict(q[0], skipped=True), q[1]],
            {"n": "0", "Number": "2", "u": "yes", "extra": 10},
            "Name: yes\nextra: 10",
        )
    return h
