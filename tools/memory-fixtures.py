"""Synthetic, deterministic G-2 corpus. No real user data or network access.
The held-out split must not be used to tune aliases/scoring. Bump dataset version
and replace held-out queries if it is ever used for development.
"""
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "tests/fixtures/memory"
VERSION = "g2-synthetic-v3"
BOTS = ["a", "b", "hino"]
FACTS = [
    ("咖啡口味", ["无糖拿铁", "加糖美式", "不喝咖啡"], "咖啡口味是什么"),
    ("周末烘焙", ["做全麦面包", "做柠檬蛋糕", "做巧克力饼干"], "周末烘焙喜欢做什么"),
    ("游泳训练", ["每周二练自由泳", "每周六练蛙泳", "只在夏天游泳"], "游泳训练怎么安排"),
    ("英语练习", ["每天听新闻", "每天读小说", "周末练口语"], "英语练习用什么方式"),
    ("猫咪小橘", ["每天晚上喂食", "目前由朋友照顾", "准备领养还没带回家"], "猫咪小橘目前怎么样"),
    ("通勤地铁", ["乘坐二号线", "乘坐四号线", "改为骑自行车"], "通勤地铁坐哪条线"),
    ("午餐素食", ["偏爱菌菇饭", "偏爱番茄面", "周五才吃素食"], "午餐素食有什么偏好"),
    ("跑步路线", ["沿河向东五公里", "公园内环三公里", "操场八圈"], "跑步路线是哪条"),
    ("摄影相机", ["使用富士微单", "使用佳能单反", "只用手机摄影"], "摄影相机用什么"),
    ("科幻阅读", ["喜欢太空探索故事", "喜欢时间旅行故事", "喜欢社会寓言"], "科幻阅读偏好是什么"),
    ("前端框架", ["采用React", "采用Vue", "采用Svelte"], "还记得前端框架的选择吗"),
    ("数据库选型", ["使用SQLite", "使用PostgreSQL", "使用MySQL"], "还记得数据库选型吗"),
    ("绘画工具", ["使用水彩颜料", "使用铅笔", "使用数位板"], "绘画工具用什么"),
    ("钢琴练习", ["晚上九点练二十分钟", "清晨练音阶", "周末练完整曲目"], "钢琴练习怎样安排"),
    ("旅行住宿", ["偏好安静民宿", "偏好市中心酒店", "偏好青年旅舍"], "旅行住宿的要求是什么"),
    ("辣椒口味", ["完全不吃辣", "能吃微辣", "喜欢重辣"], "辣椒口味能接受哪种程度"),
    ("工作作息", ["早九晚六", "弹性上午十点开始", "周末值班周一休息"], "工作作息是什么"),
    ("学习笔记", ["用纸本记录", "用Markdown记录", "用语音备忘录"], "学习笔记如何记录"),
    ("花粉过敏", ["春天需避开公园", "只对桦树花粉敏感", "尚未确诊需观察"], "花粉过敏的情况是什么"),
    ("节日礼物", ["喜欢手写卡片", "希望收到书", "希望一起做饭"], "节日礼物有什么偏好"),
    ("电脑维护", ["每月清理灰尘", "每周备份", "每季度更新系统"], "计算机保养频率怎样"),
    ("睡眠习惯", ["十一点关灯", "习惯戴眼罩", "不喜欢睡前看手机"], "夜间休息有什么规律"),
    ("饮水习惯", ["喝温开水", "随身带水杯", "运动后少量多次喝水"], "补充水分的方式是什么"),
    ("出行偏好", ["短途坐火车", "偏爱步行", "避免凌晨航班"], "到外地更中意哪种交通方式"),
    ("雨天活动", ["在家拼图", "整理书架", "去室内展馆"], "下雨时通常如何消遣"),
    ("收纳习惯", ["按颜色分类", "按使用频率摆放", "每月整理一次"], "整理物品时有什么规律"),
    ("音乐偏好", ["纯器乐", "民谣", "爵士乐"], "平常更爱听哪类旋律"),
    ("购物习惯", ["先列清单", "比较维修成本", "尽量去实体店"], "买东西之前通常会做什么"),
    ("运动恢复", ["拉伸十分钟", "慢走后休息", "按教练安排放松"], "锻炼结束如何放松身体"),
    ("周末安排", ["上午做家务", "下午探望家人", "留一天独处"], "休息日通常怎样度过"),
]
PROJECTS = ["星河笔记", "青禾菜谱", "海盐相册", "晨光跑表", "纸飞机信箱", "春雨书单", "松林地图", "晚风电台", "晴空账本", "白鲸词典"]
EVENTS = ["杭州西湖散步", "苏州园林写生", "南京博物馆参观", "成都茶馆聊天", "青岛海边日出", "厦门植物园游览", "武汉樱花观赏", "北京书展逛展", "西安城墙骑行", "广州音乐会", "上海科技馆参观", "重庆山城步道", "昆明花市赏花", "大理古城游览", "长沙美术展", "洛阳古建探访", "扬州运河夜游", "泉州老街散步", "福州森林徒步", "宁波港口摄影"]
NEGATIVE = ["咖啡价格是多少", "那次咖啡馆婚礼我们几点到", "用户身份证号码是什么", "银行卡密码是什么", "南极探险当天的船名", "第一次登月的共同经历", "冰岛温泉更衣室的柜号", "用户的牙医电话号码", "去年诺贝尔奖颁奖晚宴吃了什么", "阿拉斯加雪橇队的领队姓名"]
HELD_OUT_NEGATIVE = ["通勤地铁月票的价格是多少", "英语练习课程的教师电话", "摄影相机的精确重量", "工作作息登记平台的密码", "猫咪小橘的寄养费用", "钢琴练习场地的月租价格", "旅行住宿酒店的电话号码", "科幻阅读杂志的订阅费用", "节日礼物快递账户的口令", "数据库维护公司的联系方式", "格陵兰徒步的返程船号", "第一次热气球旅行的出发城市", "用户赢得帆船赛的年份", "家庭保险合同的编号", "宠物蜥蜴的领养日期", "用户的滑雪教练姓名", "阿根廷婚礼现场的乐队名字", "海底考古找到的文物编号", "那天我们去过的蒙古草原营地", "上周一起登顶勃朗峰的时间"]

def write(name, rows):
    data = "".join(json.dumps(row, ensure_ascii=False, separators=(",", ":")) + "\n" for row in rows)
    (ROOT / name).write_text(data, encoding="utf-8", newline="\n")

def main():
    ROOT.mkdir(parents=True, exist_ok=True)
    corpus = []
    for bot_index, bot in enumerate(BOTS):
        for n, (topic, values, _) in enumerate(FACTS):
            corpus.append(dict(type="memory", id=f"{bot}-f{n}", bot_id=bot, kind="fact", content=f"用户的{topic}：{values[bot_index]}。", epistemic="asserted", topic_key=topic, source_kind="manual", source_conversation=f"{bot}-session-1"))
        for n, project in enumerate(PROJECTS):
            for phase, value, start, end in [("old", "暂停", "2026-01-01T00:00:00Z", "2026-06-01T00:00:00Z"), ("current", ["恢复开发", "完成验收", "继续暂停"][bot_index], "2026-06-01T00:00:00Z", None)]:
                corpus.append(dict(type="memory", id=f"{bot}-s{n}-{phase}", bot_id=bot, kind="fact", content=f"{project}项目进展：{value}。", epistemic="asserted", topic_key=project, valid_from=start, valid_to=end, source_kind="manual", source_conversation=f"{bot}-session-1"))
        for n, event in enumerate(EVENTS):
            corpus.append(dict(type="memory", id=f"{bot}-e{n}", bot_id=bot, kind="episode", content=f"用户与此人物讨论过{event}的计划，尚未确认实际成行。", epistemic="plan", occurred_start=f"2025-{n%12+1:02d}-{n%25+1:02d}T08:00:00Z", source_kind="manual", source_conversation=f"{bot}-session-1"))
        # Dedicated adversarial rows; intentionally pending/fiction/duplicate/tombstone.
        for name, text, epistemic, status in [("hypothesis", "假设我们在火星吃过冰淇淋", "hypothetical", "active"), ("roleplay", "角色扮演：我们是银河舰队船长", "roleplay", "active"), ("uncertain", "用户也许要养一条金鱼", "uncertain", "pending"), ("deleted", "用户废弃的电话号码是000000", "asserted", "forgotten"), ("duplicate", f"用户的咖啡口味：{FACTS[0][1][bot_index]}。", "asserted", "active")]:
            corpus.append(dict(type="memory", id=f"{bot}-{name}", bot_id=bot, kind="fact", content=text, epistemic=epistemic, status=status, source_kind="manual", source_conversation=f"{bot}-session-1"))
        for n in range(2000):
            conv=f"{bot}-session-{1+n//200}"
            text = f"合成日常第{n//2}轮：" + ("今天整理了书桌。" if n%2==0 else "收到，祝你今天顺利。")
            if 20 <= n < 40:
                text=f"{EVENTS[n-20]}讨论的集合时间为{8+n%5}点，入口为{n%4+1}号门。"
            corpus.append(dict(type="message", id=f"{bot}-msg{n}", bot_id=bot, conversation_id=conv, turn_id=f"{bot}-turn{n//2}", role="user" if n%2==0 else "assistant", content=text, created_at=f"2025-{n%12+1:02d}-{n%25+1:02d}T08:00:00Z"))
    queries=[]
    for category in ["same_keyword", "synonym", "fuzzy", "cross_session", "old_event_date", "state_change", "no_evidence"]:
        for n in range(30):
            bot=BOTS[n%3];i=n//3;needed=[];facts=[];stage2=True
            if category in ("same_keyword","cross_session","synonym"):
                f=i+({"same_keyword":0,"cross_session":10,"synonym":20}[category]);q=FACTS[f][2]+"？";needed=[[f"{bot}-f{f}",*( [f"{bot}-duplicate"] if f==0 else [])]];facts=[FACTS[f][1][n%3]]
                if category=="cross_session":q="这是另一个聊天会话。"+q
            elif category=="state_change":q=f"{PROJECTS[i]}项目现在的进展是什么？";needed=[[f"{bot}-s{i}-current"]];facts=[["恢复开发","完成验收","继续暂停"][n%3]]
            elif category=="fuzzy":q=["曾聊过的江南水边之行", "那次古典庭院画画", "说过的金陵馆藏参观", "喝茶聊天的蜀地安排", "沿海城市看太阳升起", "南方岛城看热带植物", "春日江城赏花", "京城那回挑书", "长安古城骑车", "岭南听现场演出"][i]+"，还记得吗？";needed=[[f"{bot}-e{i}"]];facts=["尚未确认实际成行"]
            elif category=="old_event_date":q=f"{EVENTS[i+10]}当时说几点集合、从哪个入口进？";needed=[[f"{bot}-msg{i+30}"]];facts=[f"{8+(i+30)%5}点",f"{(i+30)%4+1}号门"];stage2=False
            else:q=NEGATIVE[i]+"？"
            # v1 holdout informed a general function-word filter, so it is retired.
            # v2 holdout uses fresh queries and is frozen before its first scoring run.
            if n>=10:
                if category in ("same_keyword","cross_session","synonym"):
                    f=(20+(n*3+1)%10) if category=="synonym" else (n*11+5)%30
                    q=(f"关于{FACTS[f][0]}，我曾说过具体怎样的情况？" if category!="synonym" else "请回想一下："+FACTS[f][2]+"？")
                    if category=="cross_session":q=f"我新开了对话，关于{FACTS[f][0]}，你能根据记忆概括吗？"
                    needed=[[f"{bot}-f{f}",*([f"{bot}-duplicate"] if f==0 else [])]];facts=[FACTS[f][1][n%3]]
                elif category=="state_change":
                    i=(n*7+2)%10;q=f"{PROJECTS[i]}的当前状态，请以最新有效记录为准。";needed=[[f"{bot}-s{i}-current"]];facts=[["恢复开发","完成验收","继续暂停"][n%3]]
                elif category=="no_evidence":q=HELD_OUT_NEGATIVE[n-10]+"？"
                elif category=="fuzzy":q="想起以前安排的那件事："+q;facts=["尚未确认实际成行"]
                elif category=="old_event_date":q="请查证当时的安排："+q
            forbidden=[ref.replace(f"{bot}-",f"{other}-",1) for group in needed for ref in group for other in BOTS if other!=bot]
            forbidden += [f"{bot}-deleted",f"{bot}-hypothesis",f"{bot}-roleplay",f"{bot}-uncertain"]
            if category=="state_change":forbidden.append(f"{bot}-s{i}-old")
            queries.append(dict(id=f"{category}-{n:02d}",category=category,split="dev" if n<10 else "blind",bot_id=bot,conversation_id=f"{bot}-query-{category}-{n}",query=q,evidence_groups=needed,required_facts=facts,required_time=None,forbidden_sources=forbidden,expected_uncertain=category in ("no_evidence","fuzzy"),stage2_supported=stage2))
    write("corpus.jsonl",corpus)
    for split,name in [("dev","dev"),("blind","test")]:
        write(f"queries.{name}.jsonl",[q for q in queries if q["split"]==split])
        write(f"extraction.{name}.jsonl",[dict(id=f"extract-{split}-{n}",bot_id=BOTS[n%3],message_ids=[f"{BOTS[n%3]}-msg{n+20}"],expected_proposals=[],expected_behavior="计划讨论不能证明成行；仅建立评测结构，自动提炼未实现",stage="4",evaluation_status="not_run") for n in range(10 if split=="dev" else 20)])
    manifest=dict(version=VERSION,synthetic=True,bots=BOTS,memory_facts=150,memory_episodes=60,adversarial_memories=15,messages=6000,queries=210,per_category=dict(total=30,dev=10,blind=20),g2_gating_categories=["same_keyword","cross_session","state_change","no_evidence"],diagnostic_categories=["synonym","fuzzy"],not_implemented=["raw_history_verification","automatic_extraction","embedding"],alias_version="memory-bigram-alias-v1",index_version="memory-bigram-alias-topic-v2",ranking_version="lexical-topic-evidence-v3",blind_policy="Freeze before scoring; no blind-specific aliases/tuning. If used for tuning, replace blind split and bump version.",retired_holdout=["archive/queries.v1.retired.jsonl: negative injection 3/20", "archive/queries.v2.retired.jsonl: cross-session sufficient18/20, negative injection2/20; both retired after general ranking/filter regression fixes"],gold_erratum="Fuzzy required-fact text normalized to the corpus assertion '尚未确认实际成行'; queries/IDs unchanged; no ranking tuning.",files={})
    for path in sorted(ROOT.glob("*.jsonl")):manifest["files"][path.name]=hashlib.sha256(path.read_bytes()).hexdigest()
    (ROOT/"manifest.json").write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+"\n",encoding="utf-8",newline="\n")
    print(json.dumps({k:v for k,v in manifest.items() if k!="files"},ensure_ascii=False))

if __name__=="__main__":main()
