"""Isolated demo gateway. Never logs prompts or headers."""
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Model(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status, data):
        raw = json.dumps(data, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self):
        self.reply(200 if self.path == "/health" else 404, {})

    def do_POST(self):
        if self.path != "/v1/chat/completions":
            return self.reply(404, {})
        try:
            size = int(self.headers["Content-Length"])
            if not 0 < size <= 1048576:
                return self.reply(413, {})
            request = json.loads(self.rfile.read(size))
            content = request["messages"][-1]["content"]
            try:
                entry = json.loads(content)["sha"]
            except (ValueError, KeyError, TypeError):
                entry = content[:32]
            if not isinstance(entry, str) or not entry:
                raise ValueError
        except (ValueError, KeyError, IndexError, TypeError):
            return self.reply(400, {})
        result = {
            "decision": "PASS", "summary": "演示模型固定响应，未运行真实评审",
            "evidence": [{"source": "demo", "entry": entry}],
            "recommendations": [],
        }
        self.reply(200, {
            "id": "demo", "object": "chat.completion", "model": "demo",
            "choices": [{"index": 0, "finish_reason": "stop",
                         "message": {"role": "assistant", "content": json.dumps(result)}}],
            "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0},
        })


ThreadingHTTPServer(("0.0.0.0", 8000), Model).serve_forever()
