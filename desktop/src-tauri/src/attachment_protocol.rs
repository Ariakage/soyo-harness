//! Tauri URI-scheme handler for `soyo-attachment://` previews.
//! Resolution lives in the helper (staged drafts and session media are
//! host-side); this module proxies the request over IPC and maps the payload
//! onto an HTTP response with strict content headers. The handler answers
//! asynchronously so a slow or unresponsive helper never stalls the webview
//! protocol callback thread.

use crate::DesktopState;
use base64::{Engine, engine::general_purpose::STANDARD};
use soyo_ipc::types::AttachmentPayloadDto;
use tauri::Manager;
use tauri::http::{Response, StatusCode};

fn error_response(status: StatusCode, msg: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "private, no-store")
        .body(msg.as_bytes().to_vec())
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

fn into_http_response(payload: AttachmentPayloadDto) -> Response<Vec<u8>> {
    let status = StatusCode::from_u16(payload.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = STANDARD
        .decode(payload.body_b64.as_bytes())
        .unwrap_or_default();
    Response::builder()
        .status(status)
        .header("Content-Type", payload.content_type)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "private, no-store")
        .body(body)
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

pub fn register_attachment_protocols(
    builder: tauri::Builder<tauri::Wry>,
) -> tauri::Builder<tauri::Wry> {
    let make_handler = || {
        move |ctx: tauri::UriSchemeContext<'_, tauri::Wry>,
              request: tauri::http::Request<Vec<u8>>,
              responder: tauri::UriSchemeResponder| {
            let handle = ctx.app_handle().clone();
            let method = request.method().as_str().to_owned();
            let uri = request.uri().to_string();
            // The protocol callback runs on the webview protocol thread (the
            // main thread on macOS); blocking it on helper IPC freezes the UI
            // for every attachment preview while the helper is busy. Resolve
            // the request on the async runtime instead and hand the result to
            // the responder once the IPC completes.
            tauri::async_runtime::spawn(async move {
                let state = handle.state::<DesktopState>();
                let response = match state.fetch_attachment(&method, &uri).await {
                    Ok(payload) => into_http_response(payload),
                    Err(err) => error_response(StatusCode::BAD_GATEWAY, &err.message),
                };
                responder.respond(response);
            });
        }
    };
    builder
        .register_asynchronous_uri_scheme_protocol("soyo-attachment", make_handler())
        .register_asynchronous_uri_scheme_protocol("saya-attachment", make_handler())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(res: &Response<Vec<u8>>, name: &str) -> String {
        res.headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    }

    #[test]
    fn error_response_carries_status_and_hardening_headers() {
        let res = error_response(StatusCode::BAD_GATEWAY, "helper is unreachable");
        assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(header(&res, "Content-Type"), "text/plain; charset=utf-8");
        assert_eq!(header(&res, "X-Content-Type-Options"), "nosniff");
        assert_eq!(header(&res, "Cache-Control"), "private, no-store");
        assert_eq!(res.body().as_slice(), b"helper is unreachable");
    }

    #[test]
    fn payload_maps_onto_http_response() {
        let payload = AttachmentPayloadDto {
            status: 200,
            content_type: "image/png".into(),
            body_b64: STANDARD.encode(b"pngbytes"),
        };
        let res = into_http_response(payload);
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(header(&res, "Content-Type"), "image/png");
        assert_eq!(header(&res, "Cache-Control"), "private, no-store");
        assert_eq!(res.body().as_slice(), b"pngbytes");
    }

    #[test]
    fn invalid_status_and_body_fall_back_to_a_safe_response() {
        let payload = AttachmentPayloadDto {
            // Below the 100..=999 range `StatusCode::from_u16` accepts.
            status: 42,
            content_type: "text/plain".into(),
            body_b64: "not valid base64!!".into(),
        };
        let res = into_http_response(payload);
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(res.body().is_empty());
    }
}
