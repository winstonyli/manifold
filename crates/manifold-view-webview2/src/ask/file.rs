//! File asks: an `<input type=file>` chooser. The engine's own dialog never opens: `Page.setInterceptFileChooserDialog`
//! makes it a `Page.fileChooserOpened` event that names the input by `backendNodeId`. The input is read (its `accept`,
//! `multiple` and `webkitdirectory`), the app is asked, and the answer's paths go back through
//! `DOM.setFileInputFiles`. A chooser that cannot be read raises no ask, and the page sees the pick end unanswered.

use manifold_view_protocol::{Answer, Ask};
use serde_json::{json, Value};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;

use super::{Asks, Handle};
use crate::cdp;

/// Reads the input's chooser-relevant properties; a node that is not an input gives empty ones.
const READ_NODE: &str = "function(){return JSON.stringify({accept:this.accept,multiple:this.multiple,\
folder:!!(this.webkitdirectory||this.hasAttribute('webkitdirectory'))})}";

/// Intercepts the engine's file choosers. Either call failing is an error: a chooser left uncaught opens the native
/// dialog.
pub(super) fn register(webview: &ICoreWebView2, asks: &Asks) -> Result<(), webview2_com::Error> {
    let (wv, table) = (webview.clone(), asks.clone());
    cdp::on_event(webview, "Page.fileChooserOpened", move |ev| on_chooser(&wv, &table, &ev))?;
    for (method, params) in [("Page.enable", "{}"), ("Page.setInterceptFileChooserDialog", r#"{"enabled":true}"#)] {
        cdp::call_blocking(webview, method, params).map_err(webview2_com::Error::WindowsError)?;
    }
    Ok(())
}

/// The chain `DOM.resolveNode` -> `Runtime.callFunctionOn` -> the ask. A navigation in between (`withdraw_all` bumps
/// the generation) drops it at the last step, since the input is gone.
fn on_chooser(webview: &ICoreWebView2, asks: &Asks, event: &Value) {
    let Some(node) = event["backendNodeId"].as_i64() else { return };
    resolve(webview, asks, node, asks.generation.get(), true);
}

/// Resolves `node` to an object. Once, a failure turns `DOM` on and tries again: the node id only resolves with the
/// DOM domain enabled (the hook spike's finding).
fn resolve(webview: &ICoreWebView2, asks: &Asks, node: i64, generation: u64, retry: bool) {
    let (wv, table) = (webview.clone(), asks.clone());
    cdp::call(webview, "DOM.resolveNode", &json!({ "backendNodeId": node }).to_string(), move |reply| {
        let object = reply.and_then(|r| serde_json::from_str::<Value>(&r).ok());
        match object.as_ref().and_then(|v| v["object"]["objectId"].as_str()) {
            Some(object) => read(&wv, &table, node, generation, object),
            None if retry => {
                let again = (wv.clone(), table.clone());
                cdp::call(&wv, "DOM.enable", "{}", move |_| resolve(&again.0, &again.1, node, generation, false));
            }
            None => {}
        }
    });
}

fn read(webview: &ICoreWebView2, asks: &Asks, node: i64, generation: u64, object: &str) {
    let params = json!({ "objectId": object, "functionDeclaration": READ_NODE, "returnByValue": true });
    let table = asks.clone();
    cdp::call(webview, "Runtime.callFunctionOn", &params.to_string(), move |reply| {
        if table.generation.get() != generation {
            return;
        }
        if let Some(ask) = reply.as_deref().and_then(file_ask) {
            table.borrow_mut().ask(Handle::File { node }, ask);
        }
    });
}

/// The ask a `Runtime.callFunctionOn` reply of `READ_NODE` describes.
fn file_ask(reply: &str) -> Option<Ask> {
    let reply: Value = serde_json::from_str(reply).ok()?;
    let props: Value = serde_json::from_str(reply["result"]["value"].as_str()?).ok()?;
    Some(Ask::File {
        accept: parse_accept(props["accept"].as_str().unwrap_or("")),
        multiple: props["multiple"].as_bool().unwrap_or(false),
        folder: props["folder"].as_bool().unwrap_or(false),
    })
}

/// An `accept` attribute's tokens: split on `,`, trimmed, lower-cased, empty ones dropped.
pub(crate) fn parse_accept(attr: &str) -> Vec<String> {
    attr.split(',').map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()).collect()
}

/// Puts the app's picks in the input. A cancel sends nothing: the input stays as the page had it.
pub(super) fn complete(webview: &ICoreWebView2, node: i64, answer: Answer) {
    if let Answer::Files(files) = answer {
        cdp::call(
            webview,
            "DOM.setFileInputFiles",
            &json!({ "files": files, "backendNodeId": node }).to_string(),
            |_| {},
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{file_ask, parse_accept};
    use manifold_view_protocol::Ask;

    #[test]
    fn parse_accept_splits_and_lowercases() {
        assert_eq!(parse_accept(" .PNG, image/* ,"), [".png", "image/*"]);
    }

    #[test]
    fn a_node_reply_becomes_a_file_ask() {
        let reply = r#"{"result":{"type":"string","value":"{\"accept\":\".PNG,image/*\",\"multiple\":true,\"folder\":false}"}}"#;
        let ask = Ask::File { accept: vec![".png".into(), "image/*".into()], multiple: true, folder: false };
        assert_eq!(file_ask(reply), Some(ask));
        assert_eq!(file_ask(r#"{"exceptionDetails":{}}"#), None);
    }
}
