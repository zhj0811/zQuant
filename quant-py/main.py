# -*- coding: utf-8 -*-
import time
from datetime import datetime, timedelta
from typing import Optional
import requests

# ----------------- 配置区域 -----------------
# 替换为你的企业微信机器人 Webhook 地址
WECHAT_WEBHOOK_URL = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=87a67860-86b1-4119-b3ed-bcd4e1cccd49"

# 波动触发阈值比例（0.01 表示上下波动 1%）
FLUCTUATION_THRESHOLD = 0.01

# 检查间隔（单位：秒）
CHECK_INTERVAL = 180
# --------------------------------------------

next_timestamp = 0  # 记录下一次发送每日早报的日期，防止重复推送
anchor_price = None          # 当前生效的波动基准价


def get_realtime_gold_price():
    """获取实时金价（基于华安黄金ETF 518880 现价换算为每克单价）"""
    url = "http://hq.sinajs.cn/list=sh518880"
    headers = {"Referer": "http://finance.sina.com.cn"}
    try:
        response = requests.get(url, headers=headers, timeout=5)
        text = response.text
        data = text.split(",")
        if len(data) > 3:
            current_etf_price = float(data[3])
            gold_price_per_gram = round(current_etf_price * 100, 2)
            return gold_price_per_gram
    except Exception as e:
        print(f"获取金价失败: {e}")
    return None


def send_wechat_notice(content):
    """通用企业微信消息发送函数"""
    payload = {
        "msgtype": "text",
        "text": {
            "content": content
        }
    }
    try:
        res = requests.post(WECHAT_WEBHOOK_URL, json=payload, timeout=5)
        if res.json().get("errcode") == 0:
            print("成功发送企微通知")
        else:
            print(f"企微通知发送失败: {res.text}")
    except Exception as e:
        print(f"发送企微通知异常: {e}")

def get_next_timestamp(now: Optional[datetime] = None) -> int:
    now = now or datetime.now().astimezone()
    target = now.replace(hour=10, minute=0, second=0, microsecond=0)
    if now >= target:
        target = target + timedelta(days=1)
    return int(target.timestamp())

def main():
    global next_timestamp, anchor_price
    print("黄金价格监控服务已启动...")

    while True:
        now = datetime.now()
        current_price = get_realtime_gold_price()

        if current_price is not None:

            if current_price == 0:
                print(f"[{now.strftime('%Y-%m-%d %H:%M:%S')}] 当前金价为 0，跳过本轮监控")
                time.sleep(CHECK_INTERVAL)
                continue

            # 兜底：若启动时未能获取到价格，首次轮询成功时初始化基准价
            if anchor_price is None:
                anchor_price = current_price
                print(f"[{now.strftime('%Y-%m-%d %H:%M:%S')}] 初始化基准金价: {anchor_price} 元/克")

            pct_change = (current_price - anchor_price) / anchor_price
            print(
                f"[{now.strftime('%Y-%m-%d %H:%M:%S')}] "
                f"当前金价: {current_price} 元/克 | 基准价: {anchor_price} 元/克 | 偏离: {pct_change * 100:+.2f}%"
            )

            # 2. 【每天上午 10:00 左右 或第一次启动 推送一次报告】
            if now.astimezone().timestamp() >= next_timestamp:
                daily_content = (
                    f"📊 【黄金价格提醒】\n"
                    f"----------------------\n"
                    f"当前实时金价: {current_price} 元/克\n"
                    f"当前波动基准: {anchor_price} 元/克\n"
                    f"当前播报时间: {now.strftime('%Y-%m-%d %H:%M')}\n"
                    f"状态: 持续监控中..."
                )
                send_wechat_notice(daily_content)
                next_timestamp = get_next_timestamp()

            # 3. 【相对基准价上下波动超 1% 预警并滚动更新基准价】
            if abs(pct_change) >= FLUCTUATION_THRESHOLD:
                direction = "上涨" if pct_change > 0 else "下跌"
                icon = "📈" if pct_change > 0 else "📉"
                prev_anchor = anchor_price

                alert_content = (
                    f"{icon} 【黄金波动超 {FLUCTUATION_THRESHOLD * 100:.1f}% 提醒】\n"
                    f"----------------------\n"
                    f"变动方向: {direction} ({pct_change * 100:+.2f}%)\n"
                    f"当前实时金价: {current_price} 元/克\n"
                    f"上一基准金价: {prev_anchor} 元/克\n"
                    f"新基准金价: {current_price} 元/克"
                )
                send_wechat_notice(alert_content)

                # 将当前价格设为新的基准价，继续监控下一轮 1% 波动
                anchor_price = current_price

        time.sleep(CHECK_INTERVAL)


if __name__ == "__main__":
    main()