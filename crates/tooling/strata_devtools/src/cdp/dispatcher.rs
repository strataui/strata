use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use super::{
    build_cdp_tree_from_blueprint, build_cdp_tree_from_ir, escape_json, format_computed_style,
    CdpDomNode, WebSocketFrame, WebSocketOpcode,
};

/// Thread-safe live DevTools state synchronized from runtime.
#[derive(Debug, Clone, Default)]
pub struct DevToolsState {
    pub dom_tree: Option<CdpDomNode>,
    pub node_styles: HashMap<u64, Vec<(String, String)>>,
    pub runtime_signals: HashMap<String, String>,
    pub frame_count: u64,
    pub layout_count: u64,
    pub layout_duration_sec: f64,
    pub recalc_style_count: u64,
    pub recalc_style_duration_sec: f64,
    pub js_heap_used_bytes: usize,
    pub js_heap_total_bytes: usize,
    pub highlighted_node_id: Option<u64>,
}

/// Incoming Chrome DevTools Protocol JSON-RPC request.
#[derive(Debug, Clone, PartialEq)]
pub struct CdpRequest {
    pub id: u64,
    pub method: String,
    pub params: String,
}

impl CdpRequest {
    /// Zero-dependency parser for standard CDP JSON-RPC requests: `{"id": 1, "method": "DOM.getDocument", ...}`.
    pub fn parse(raw_json: &str) -> Result<Self, &'static str> {
        let trimmed = raw_json.trim();
        if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
            return Err("Invalid JSON object");
        }

        let id = Self::extract_u64_field(trimmed, "\"id\"").unwrap_or(0);
        let method = Self::extract_string_field(trimmed, "\"method\"").unwrap_or_default();

        Ok(Self {
            id,
            method,
            params: trimmed.to_string(),
        })
    }

    pub fn get_u64_param(&self, key: &str) -> Option<u64> {
        let field_key = format!("\"{}\"", key);
        Self::extract_u64_field(&self.params, &field_key)
    }

    pub fn get_string_param(&self, key: &str) -> Option<String> {
        let field_key = format!("\"{}\"", key);
        Self::extract_string_field(&self.params, &field_key)
    }

    fn extract_string_field(json: &str, field_key: &str) -> Option<String> {
        let key_idx = json.find(field_key)?;
        let rest = &json[key_idx + field_key.len()..];
        let colon_idx = rest.find(':')?;
        let val_rest = rest[colon_idx + 1..].trim_start();
        if !val_rest.starts_with('"') {
            return None;
        }
        let end_quote = val_rest[1..].find('"')?;
        Some(val_rest[1..1 + end_quote].to_string())
    }

    fn extract_u64_field(json: &str, field_key: &str) -> Option<u64> {
        let key_idx = json.find(field_key)?;
        let rest = &json[key_idx + field_key.len()..];
        let colon_idx = rest.find(':')?;
        let val_rest = rest[colon_idx + 1..].trim_start();
        let mut digits = String::new();
        for ch in val_rest.chars() {
            if ch.is_ascii_digit() {
                digits.push(ch);
            } else if !digits.is_empty() {
                break;
            }
        }
        digits.parse::<u64>().ok()
    }
}

/// Outgoing Chrome DevTools Protocol JSON-RPC response.
#[derive(Debug, Clone, PartialEq)]
pub struct CdpResponse {
    pub id: u64,
    pub result: Option<String>,
    pub error: Option<String>,
}

impl CdpResponse {
    pub fn success(id: u64, result_json: impl Into<String>) -> Self {
        Self {
            id,
            result: Some(result_json.into()),
            error: None,
        }
    }

    pub fn error(id: u64, message: impl Into<String>) -> Self {
        Self {
            id,
            result: None,
            error: Some(message.into()),
        }
    }

    /// Serializes response to standard JSON.
    pub fn to_json(&self) -> String {
        if let Some(err) = &self.error {
            format!(
                r#"{{"id":{},"error":{{"code":-32601,"message":"{}"}}}}"#,
                self.id, err
            )
        } else {
            let res = self.result.as_deref().unwrap_or("{}");
            format!(r#"{{"id":{},"result":{}}}"#, self.id, res)
        }
    }
}

/// Chrome DevTools Protocol Domain Dispatcher.
#[derive(Debug, Clone, Default)]
pub struct CdpDispatcher {
    pub state: Arc<RwLock<DevToolsState>>,
}

impl CdpDispatcher {
    pub fn new() -> Self {
        Self {
            state: Arc::new(RwLock::new(DevToolsState::default())),
        }
    }

    pub fn with_state(state: Arc<RwLock<DevToolsState>>) -> Self {
        Self { state }
    }

    /// Updates live inspector state from a `UiIrGraph` and node styles.
    pub fn update_from_ir(
        &self,
        graph: &strata_dom::UiIrGraph,
        styles: &HashMap<u64, strata_style::ComputedStyle>,
        frame_count: u64,
        layout_count: u64,
    ) {
        if let Ok(mut state) = self.state.write() {
            state.dom_tree = build_cdp_tree_from_ir(graph);
            state.frame_count = frame_count;
            state.layout_count = layout_count;
            state.recalc_style_count = layout_count;

            state.node_styles.clear();
            for (&id, style) in styles {
                state.node_styles.insert(id, format_computed_style(style));
            }
        }
    }

    /// Updates live inspector state from a `NodeBlueprint` and node styles.
    pub fn update_from_blueprint(
        &self,
        blueprint: &strata_dom::NodeBlueprint,
        styles: &HashMap<u64, strata_style::ComputedStyle>,
        frame_count: u64,
        layout_count: u64,
    ) {
        if let Ok(mut state) = self.state.write() {
            state.dom_tree = Some(build_cdp_tree_from_blueprint(blueprint));
            state.frame_count = frame_count;
            state.layout_count = layout_count;
            state.recalc_style_count = layout_count;

            state.node_styles.clear();
            for (&id, style) in styles {
                state.node_styles.insert(id, format_computed_style(style));
            }
        }
    }

    /// Sets explicit performance metrics on the dispatcher state.
    pub fn set_metrics(
        &self,
        frame_count: u64,
        layout_count: u64,
        layout_duration_sec: f64,
        recalc_style_duration_sec: f64,
        heap_used_bytes: usize,
    ) {
        if let Ok(mut state) = self.state.write() {
            state.frame_count = frame_count;
            state.layout_count = layout_count;
            state.layout_duration_sec = layout_duration_sec;
            state.recalc_style_duration_sec = recalc_style_duration_sec;
            state.js_heap_used_bytes = heap_used_bytes;
        }
    }

    /// Records a live reactive signal or component state property for DevTools inspection.
    pub fn update_runtime_signal(&self, name: &str, value: &str) {
        if let Ok(mut state) = self.state.write() {
            state
                .runtime_signals
                .insert(name.to_string(), value.to_string());
        }
    }

    /// Dispatches incoming CDP requests to supported domains (`DOM`, `CSS`, `Performance`, `Page`, `Runtime`).
    pub fn handle_request(&self, request: &CdpRequest) -> CdpResponse {
        match request.method.as_str() {
            "DOM.enable" | "CSS.enable" | "Page.enable" | "Network.enable"
            | "Performance.enable" | "Runtime.enable" | "DOM.requestChildNodes" => {
                CdpResponse::success(request.id, "{}")
            }
            "DOM.getDocument"
            | "DOM.highlightNode"
            | "DOM.hideHighlight"
            | "DOM.setNodeValue"
            | "DOM.setAttributeValue"
            | "DOM.removeAttribute"
            | "DOM.querySelector"
            | "DOM.querySelectorAll" => self.handle_dom_request(request),
            "CSS.getComputedStyleForNode"
            | "CSS.setStyleTexts"
            | "CSS.getMatchedStylesForNode" => self.handle_css_request(request),
            "Performance.getMetrics" => self.handle_performance_metrics(request),
            "Page.getResourceTree" => CdpResponse::success(
                request.id,
                r#"{"frameTree":{"frame":{"id":"1","mimeType":"text/html","securityOrigin":"strata://app","url":"strata://app"}}}"#,
            ),
            "Runtime.evaluate" | "Runtime.getProperties" => self.handle_runtime_request(request),
            other => CdpResponse::error(request.id, format!("Method '{}' not implemented", other)),
        }
    }

    fn handle_dom_request(&self, request: &CdpRequest) -> CdpResponse {
        match request.method.as_str() {
            "DOM.getDocument" => {
                let state = self.state.read().unwrap();
                if let Some(tree) = &state.dom_tree {
                    CdpResponse::success(request.id, format!(r#"{{"root":{}}}"#, tree.to_json()))
                } else {
                    CdpResponse::success(
                        request.id,
                        r##"{"root":{"nodeId":1,"nodeType":9,"nodeName":"#document","children":[{"nodeId":2,"nodeType":1,"nodeName":"strata-root","childNodeCount":0}]}}"##,
                    )
                }
            }
            "DOM.highlightNode" => {
                let node_id = request.get_u64_param("nodeId");
                if let Ok(mut state) = self.state.write() {
                    state.highlighted_node_id = node_id;
                }
                CdpResponse::success(request.id, r#"{"highlighted":true}"#)
            }
            "DOM.hideHighlight" => {
                if let Ok(mut state) = self.state.write() {
                    state.highlighted_node_id = None;
                }
                CdpResponse::success(request.id, "{}")
            }
            "DOM.setNodeValue" => {
                let node_id = request.get_u64_param("nodeId").unwrap_or(0);
                let value = request.get_string_param("value").unwrap_or_default();
                if let Ok(mut state) = self.state.write() {
                    if let Some(tree) = &mut state.dom_tree {
                        tree.set_node_value(node_id, &value);
                    }
                }
                CdpResponse::success(request.id, "{}")
            }
            "DOM.setAttributeValue" => {
                let node_id = request.get_u64_param("nodeId").unwrap_or(0);
                let name = request.get_string_param("name").unwrap_or_default();
                let value = request.get_string_param("value").unwrap_or_default();
                if let Ok(mut state) = self.state.write() {
                    if let Some(tree) = &mut state.dom_tree {
                        tree.set_attribute(node_id, &name, &value);
                    }
                }
                CdpResponse::success(request.id, "{}")
            }
            "DOM.removeAttribute" => {
                let node_id = request.get_u64_param("nodeId").unwrap_or(0);
                let name = request.get_string_param("name").unwrap_or_default();
                if let Ok(mut state) = self.state.write() {
                    if let Some(tree) = &mut state.dom_tree {
                        tree.remove_attribute(node_id, &name);
                    }
                }
                CdpResponse::success(request.id, "{}")
            }
            "DOM.querySelector" => {
                let selector = request.get_string_param("selector").unwrap_or_default();
                let state = self.state.read().unwrap();
                let found_id = state
                    .dom_tree
                    .as_ref()
                    .and_then(|t| t.query_selector(&selector))
                    .unwrap_or(0);
                CdpResponse::success(request.id, format!(r#"{{"nodeId":{}}}"#, found_id))
            }
            "DOM.querySelectorAll" => {
                let selector = request.get_string_param("selector").unwrap_or_default();
                let state = self.state.read().unwrap();
                let found_ids = state
                    .dom_tree
                    .as_ref()
                    .map(|t| t.query_selector_all(&selector))
                    .unwrap_or_default();
                let mut json = String::from(r#"{"nodeIds":["#);
                for (i, id) in found_ids.iter().enumerate() {
                    if i > 0 {
                        json.push(',');
                    }
                    json.push_str(&id.to_string());
                }
                json.push_str("]}");
                CdpResponse::success(request.id, json)
            }
            _ => unreachable!(),
        }
    }

    fn handle_css_request(&self, request: &CdpRequest) -> CdpResponse {
        match request.method.as_str() {
            "CSS.getComputedStyleForNode" => {
                let node_id = request.get_u64_param("nodeId").unwrap_or(2);
                let state = self.state.read().unwrap();
                if let Some(styles) = state.node_styles.get(&node_id) {
                    let mut json = String::from(r#"{"computedStyle":["#);
                    for (i, (name, val)) in styles.iter().enumerate() {
                        if i > 0 {
                            json.push(',');
                        }
                        json.push_str(&format!(
                            r#"{{"name":"{}","value":"{}"}}"#,
                            name,
                            escape_json(val)
                        ));
                    }
                    json.push_str("]}");
                    CdpResponse::success(request.id, json)
                } else {
                    CdpResponse::success(
                        request.id,
                        r#"{"computedStyle":[{"name":"display","value":"flex"},{"name":"box-sizing","value":"border-box"}]}"#,
                    )
                }
            }
            "CSS.setStyleTexts" => {
                let node_id = request.get_u64_param("nodeId").unwrap_or(2);
                let text = request.get_string_param("text").unwrap_or_default();
                let mut updated_props = Vec::new();
                for decl in text.split(';') {
                    let decl = decl.trim();
                    if let Some((k, v)) = decl.split_once(':') {
                        let prop_name = k.trim().to_string();
                        let prop_val = v.trim().to_string();
                        if !prop_name.is_empty() {
                            updated_props.push((prop_name, prop_val));
                        }
                    }
                }

                if let Ok(mut state) = self.state.write() {
                    let styles = state.node_styles.entry(node_id).or_default();
                    for (k, v) in &updated_props {
                        if let Some(existing) = styles.iter_mut().find(|(name, _)| name == k) {
                            existing.1 = v.clone();
                        } else {
                            styles.push((k.clone(), v.clone()));
                        }
                    }
                }

                let mut json = String::from(r#"{"styles":[{"cssProperties":["#);
                for (i, (name, val)) in updated_props.iter().enumerate() {
                    if i > 0 {
                        json.push(',');
                    }
                    json.push_str(&format!(
                        r#"{{"name":"{}","value":"{}"}}"#,
                        name,
                        escape_json(val)
                    ));
                }
                json.push_str(r#"],"shorthandEntries":[]}]}"#);
                CdpResponse::success(request.id, json)
            }
            "CSS.getMatchedStylesForNode" => CdpResponse::success(
                request.id,
                r#"{"matchedCSSRules":[],"pseudoElements":[],"inherited":[],"cssKeyframesRules":[]}"#,
            ),
            _ => unreachable!(),
        }
    }

    fn handle_performance_metrics(&self, request: &CdpRequest) -> CdpResponse {
        let state = self.state.read().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let task_dur = state.layout_duration_sec + state.recalc_style_duration_sec;
        let metrics_json = format!(
            r#"{{"metrics":[{{"name":"Timestamp","value":{:.4}}},{{"name":"Frames","value":{}}},{{"name":"LayoutCount","value":{}}},{{"name":"LayoutDuration","value":{:.6}}},{{"name":"RecalcStyleCount","value":{}}},{{"name":"RecalcStyleDuration","value":{:.6}}},{{"name":"ScriptDuration","value":0.0001}},{{"name":"TaskDuration","value":{:.6}}},{{"name":"JSHeapUsedSize","value":{}}},{{"name":"JSHeapTotalSize","value":{}}}]}}"#,
            now,
            state.frame_count.max(1),
            state.layout_count.max(1),
            state.layout_duration_sec,
            state.recalc_style_count.max(1),
            state.recalc_style_duration_sec,
            task_dur,
            state.js_heap_used_bytes.max(1024 * 1024),
            state.js_heap_total_bytes.max(2 * 1024 * 1024),
        );
        CdpResponse::success(request.id, metrics_json)
    }

    fn handle_runtime_request(&self, request: &CdpRequest) -> CdpResponse {
        match request.method.as_str() {
            "Runtime.evaluate" => {
                let expr = request.get_string_param("expression").unwrap_or_default();
                let result_val = if expr.contains("version") {
                    "Strata Reactive Engine v0.1.0"
                } else if expr.contains("metrics") {
                    let s = self.state.read().unwrap();
                    return CdpResponse::success(
                        request.id,
                        format!(
                            r#"{{"result":{{"type":"string","value":"frames={}, layouts={}"}}}}"#,
                            s.frame_count, s.layout_count
                        ),
                    );
                } else {
                    "Strata Reactive Engine v0.1.0"
                };
                CdpResponse::success(
                    request.id,
                    format!(
                        r#"{{"result":{{"type":"string","value":"{}"}}}}"#,
                        result_val
                    ),
                )
            }
            "Runtime.getProperties" => {
                let state = self.state.read().unwrap();
                let mut props_json = String::from(r#"{"result":["#);
                let mut first = true;
                for (key, val) in &state.runtime_signals {
                    if !first {
                        props_json.push(',');
                    }
                    first = false;
                    props_json.push_str(&format!(
                        r#"{{"name":"{}","value":{{"type":"string","value":"{}"}},"writable":true,"enumerable":true,"configurable":true}}"#,
                        escape_json(key),
                        escape_json(val)
                    ));
                }
                if !first {
                    props_json.push(',');
                }
                props_json.push_str(&format!(
                    r#"{{"name":"frameCount","value":{{"type":"number","value":{}}},"writable":false,"enumerable":true,"configurable":true}},{{"name":"layoutCount","value":{{"type":"number","value":{}}},"writable":false,"enumerable":true,"configurable":true}}"#,
                    state.frame_count, state.layout_count
                ));
                props_json.push_str("]}");
                CdpResponse::success(request.id, props_json)
            }
            _ => unreachable!(),
        }
    }

    /// Handles a raw WebSocket frame containing a CDP JSON-RPC text message and returns the response frame.
    pub fn handle_ws_frame(&self, frame: &WebSocketFrame) -> Option<WebSocketFrame> {
        if frame.opcode != WebSocketOpcode::Text {
            return None;
        }

        let text = std::str::from_utf8(&frame.payload).ok()?;
        let req = CdpRequest::parse(text).ok()?;
        let resp = self.handle_request(&req);
        let resp_json = resp.to_json();

        Some(WebSocketFrame {
            fin: true,
            opcode: WebSocketOpcode::Text,
            payload: resp_json.into_bytes(),
        })
    }
}
