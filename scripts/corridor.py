"""Compile the optional corridor into native, immutable party and choice pages."""
import argparse
import itertools
import json
import shutil
import sqlite3
import subprocess
import tempfile
from pathlib import Path

PACK = "nameless-corridor"
WAR = 1_855_000_000
POOLS = ((1, 2, 3), (2, 3, 5), (3, 1, 4))
POOLS += tuple(t for t in itertools.combinations(range(1, 7), 3)
               if all(set(t) != set(start) for start in POOLS))
TEAMS = range(len(POOLS))


def candidate(team, floor):
    return sorted(set(range(1, 7)) - set(POOLS[team]))[floor % 3]


SKILLS = ((5450, 92550, 57550), (37450, 19350, 94349),
          (41550, 59450, 12350), (93551, 39450, 213450),
          (89550, 81000, 229550), (36550, 79451, 33450), (16551, 36450, 41550))
NP = (100101, 200198, 300101, 400101, 500101, 600101, 700101)
RELICS = (
    ("白 · 破祀 · 神性 +5%", "蓝 · 疾风 · Quick +20% 1T", "白 · 回响 · NP 威力 +8% 1T"),
    ("蓝 · 先声 · 攻击 +15% 3T", "白 · 助阵 · 攻击 +10% 3T", "白 · 突袭 · 攻击 +20% 1T"),
    ("金 · 回拨 · 冷却 -1 各一次", "白 · 火种 · NP +10%", "金 · 燃芯 · NP +30%"),
    ("金 · 余烬 · 毅力 1000", "蓝 · 壁垒 · 防御 +20% 3T", "金 · 庇护 · 无敌 1次 3T"),
    ("金 · 透镜 · 贯通 5T", "蓝 · 赤焰 · Buster +10% 3T", "白 · 锐意 · 暴击 +15% 1次 1T"),
)


def party(team, size, swap, rank, ce, boost, aid=False):
    if size != 3 or (boost and boost not in POOLS[team]):
        raise ValueError("invalid trio")
    order = list(POOLS[team])
    if swap:
        order[0], order[-1] = order[-1], order[0]
    if aid:
        order[1] = 7
    result = []
    for pos, i in enumerate(order, 1):
        member = dict(slot=pos, svt_id=i * 100000 + 100, level=40 + 5 * rank,
                      hp=8000 + rank * 700, atk=6500 + rank * 550, ascension=4 if i == 6 and rank >= 3 else 3,
                      skill_ids=SKILLS[i-1], skill_levels=[4 + rank] * 3,
                      np_id=NP[i-1], np_level=1 + int(i == boost))
        if ce and pos == 1:
            member["equip"] = dict(svt_id=9400180, level=1, ascension=0)
        result.append(member)
    return result


def display_name(name):
    short = name.partition("·")[0]
    return (name if len(short) < 2 else short)[:8]


def story(names):
    pages = []

    def page(key, title, labels=(), line=None, members=None):
        i = len(pages)
        scene = dict(id=key, display_title=title, spot_id=WAR+200000+i,
                     quest_id=WAR+100000+i*10, script_id=WAR+300000+i,
                     dialogue=[line or title])
        if labels:
            scene["choices"] = [dict(label=label, goto_scene="start") for label in labels]
        else:
            scene["goto_scene"] = "start"
        if members:
            enemy = dict(svt_id=9933600, level=10, hp=15000, atk=1450, class_id=3,
                         skill_ids=[0]*3, skill_levels=[0]*3, np_id=200, np_level=1,
                         ai_id=1000000)
            scene["battle_encounter"] = dict(name="Prism", hp=1, source_quest=94061636,
                                             party_mode="locked_npc_only", npcs=members,
                                             waves=[[enemy]])
        pages.append(scene)

    page("start", "无记名 · 回廊", ["启程", "规则", "返回"],
         "三人组 · 招募 / 换人 · 余光 × 2")
    page("rules", "规则", line="战败 -1 余光。每战，重置。周奖：最高层，补差。")
    page("end", "登顶 · 结算", ["战报", "构筑", "离塔"])
    page("report", "战报", line="第 12 层 · 已突破 · 周奖 ≤ 100000 QP")
    page("leave", "离塔 · 确认", ["继续", "放弃 · 结算", "返回"])
    page("loss", "余光 · 0", line="结束。周奖：最高层，补差。")
    for floor in range(1, 13):
        for life in range(3):
            page(f"menu-{floor}-{life}", f"第 {floor} 层 · 余光 × {life}",
                 ["构筑", "换位 · 首尾", "离塔"])
    page("bag-empty", "构筑 · 遗物", line="无遗物")
    for group, items in enumerate(RELICS):
        for variant, item in enumerate(items):
            page(f"bag-{group}-{variant}", "构筑 · 遗物", line=item)
    size = 3
    for team in TEAMS:
        roster = POOLS[team][:size]
        for swap in range(2):
            order = list(roster)
            if swap:
                order[0], order[-1] = order[-1], order[0]
            for guest in range(1, 7):
                if guest not in roster:
                    page(f"replace-{team}-{swap}-{guest}", "招募 · " + names[guest],
                         ["换下 · " + names[i] for i in order],
                         names[guest] + " 加入 · 选 1 人离队")
            page(f"team-{team}-{size}-{swap}", "构筑 · 队伍",
                 line=" / ".join(names[i] for i in order))
            page(f"prize-{team}-{size}-{swap}", "登顶 · 择一",
                 [names[i] for i in order] + ["放弃 · 改领 10000 QP"],
                 "保留 Lv / 再临 / 技能 / NP · 送入 · 礼箱")
        for index in range(6):
            variant, option = divmod(index, 2)
            for floor in [1, 2, 4, 6, 7, 9, 10]:
                if variant and floor in (2, 7):
                    continue
                recruit = "招募 · " + names[candidate(team, floor)]
                choices = {
                    1: [recruit, "训练 · 全队", RELICS[0][variant]],
                    2: [recruit, "礼装 · 首席 NP 30%", "训练 · 全队"],
                    4: [RELICS[1][variant], recruit, "训练 · 全队"],
                    6: [RELICS[2][variant], names[roster[0]] + " · NP Lv +1", recruit],
                    7: [recruit, "首席 · NP 30% 或补给", "训练 · 全队"],
                    9: [RELICS[3][variant], recruit, "训练 · 全队"],
                    10: [RELICS[4][variant], recruit, "训练 · 全队"],
                }[floor]
                # The second pack changes a benefit as well as the presentation order.
                if option and floor in (2, 4, 7, 9, 10):
                    choices[2] = "强袭 · 下战敌 HP / ATK -10%"
                page(f"pick-{floor}-{team}-{size}-{index}", f"第 {floor} 层 · 战利品",
                     choices[option:]+choices[:option], "满级时 / 重复时：下战敌 ATK -10%")
    for floor in (3, 8):
        page(f"event-{floor}", "岔路 · " + ("镜湖" if floor == 3 else "暗流"),
             ["稳行 · 敌 HP -10%", "求援 · 2号位 " + names[7] + " / 1战",
              "险路 · 敌 HP +15% / 胜后金" if floor == 3 else "险路 · 敌 HP +15% / 强化牌"])
    for floor in (5, 11):
        page(f"camp-{floor}", f"第 {floor} 层 · 营地",
             ["余光 +1 或减伤", "训练 · 全队", "礼装 · 首席 NP 30% 或补给"],
             ("枪 · 18000 + 22000" if floor == 5 else "枪 · 30000 + 38000")
             + " / 满额时：下战敌 ATK -10%")
    def shells(ranks):
        for team, swap, rank, ce in itertools.product(TEAMS, range(2), ranks, range(2)):
            for boost in ((0, *POOLS[team]) if rank >= 3 else (0,)):
                yield team, size, swap, rank, ce, boost

    for args in shells(range(5)):
        members = party(*args)
        page("fight-" + "-".join(map(str, args)), "出击 · " + names[(members[0]["svt_id"]//100000)]
             + " Lv." + str(members[0]["level"]), members=members)
    # Complete alternate shells keep the client preview immutable during a loan.
    for args in shells(range(1, 5)):
        if args[3] != 4 and args[5]:
            continue
        page("aid-" + "-".join(map(str, args)), "援军 · " + names[7],
             members=party(*args, aid=True))
    for team, index in itertools.product(TEAMS, range(6)):
        variant, option = divmod(index, 2)
        for floor in (4, 9):
            recruit = "招募 · " + names[candidate(team, floor)]
            choices = [RELICS[1 if floor == 4 else 3][variant], recruit,
                       RELICS[4][0] if floor == 4 else "强化 · 下战敌 HP / ATK -10%"]
            page(f"risk-{floor}-{team}-{size}-{index}", "险路 · 回报",
                 choices[option:]+choices[:option])
    page("last", "第 10 层 · 战利品", ["下战 · 敌 HP -10%", "训练 · 全队", "下战 · 敌 ATK -10%"])
    # Separate script IDs keep early battles with an identical roster free of the epilogue.
    for args in shells([4]):
        page("final-" + "-".join(map(str, args)), "终层 · 双重镜",
             members=party(*args))
    return dict(pack_id=PACK, version="1.2", title="无记名 · 回廊", war_id=WAR,
                native=dict(script_base=1955100, banner="corridor.png"), scenes=pages)


def main():
    import msgpack
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("master", type=Path)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--banner", type=Path, default=Path(__file__).resolve().parents[1] / "assets/corridor.png")
    args = parser.parse_args()
    db = sqlite3.connect(args.master.resolve().as_uri() + "?mode=ro&immutable=1", uri=True)
    data = b"".join(row[0] for row in db.execute(
        "select data from canonical where name='mstSvt' order by part"))
    names = {v["id"] // 100000: display_name(v["name"])
             for v in msgpack.unpackb(data, strict_map_key=False)
             if v["id"] in {i*100000+100 for i in range(1, 8)}}
    db.close()
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output) as directory:
        root = Path(directory)
        (root / "assets").mkdir()
        shutil.copyfile(args.banner,
                        root / "assets/corridor.png")
        (root / "story.json").write_text(json.dumps(story(names)), encoding="utf8")
        subprocess.run([args.compiler.resolve(), root, args.output], check=True)


if __name__ == "__main__":
    main()
