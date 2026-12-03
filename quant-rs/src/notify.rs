use serde::Serialize;
use std::{time::Duration, error::Error};

#[derive(Serialize)]
struct TextContent<'a> {
    content: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    mentioned_list: Option<Vec<&'a str>>,
}

#[derive(Serialize)]
struct TextWebhookPayload<'a> {
    msgtype: &'static str,
    text: TextContent<'a>,
}

#[derive(Serialize)]
struct MarkdownContent<'a> {
    content: &'a str,
}

#[derive(Serialize)]
struct MarkdownWebhookPayload<'a> {
    msgtype: &'static str,
    markdown: MarkdownContent<'a>,
}

pub async fn send_wechat_text(
    client : &reqwest::Client, 
    webhook_url:  &str, 
    content: &str
) -> Result<(), Box<dyn Error>> {
    let payload = TextWebhookPayload {
        msgtype: "text",
        text: TextContent {
            content: content,
            mentioned_list: None,
        },
    };
    let response = client
    .post(webhook_url)
    .json(&payload)
    .send()
    .await?
    .error_for_status()?;
    let body = response.text().await?;
    if !body.contains("\"errcode\":0") {
        return Err(format!("发送失败: {}", body).into());
    }
    Ok(())
}

/// 发送企业微信群机器人 Markdown 通知
pub async fn send_wechat_markdown(
    client: &reqwest::Client,
    webhook_url: &str,
    content: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let payload = MarkdownWebhookPayload {
        msgtype: "markdown",
        markdown: MarkdownContent { content },
    };

    let resp = client
        .post(webhook_url)
        .json(&payload)
        .send()
        .await?
        .error_for_status()?;

    let body = resp.text().await?;
    if !body.contains("\"errcode\":0") {
        return Err(format!("微信通知返回异常: {body}").into());
    }

    Ok(())
}
