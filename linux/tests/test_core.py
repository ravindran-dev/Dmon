import json
import runpy
import unittest
from pathlib import Path
from unittest.mock import Mock


MODULE = runpy.run_path(str(Path(__file__).resolve().parents[1] / "core/dmon-core"))
Core = MODULE["Core"]
ipc = MODULE["ipc"]


class CoreRequests(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.core = Core(Path("unused.sock"))
        self.writer = Mock()

    async def dispatch(self, method, **fields):
        request = {"id": 1, "method": method, **fields}
        return await self.core.dispatch(json.dumps(request).encode(), self.writer)

    async def test_invalid_field_types_return_protocol_errors(self):
        cases = (
            ("core.version", {"params": []}, ipc.INVALID_PARAMS),
            ("core.version", {"token": []}, ipc.PERMISSION_DENIED),
            ("events.subscribe", {"params": {"topics": "theme"}}, ipc.INVALID_PARAMS),
        )
        for method, fields, code in cases:
            with self.subTest(method=method, fields=fields):
                reply = await self.dispatch(method, **fields)
                self.assertEqual(reply["id"], 1)
                self.assertEqual(reply["error"]["code"], code)
        self.assertEqual((await self.dispatch("core.version"))["result"]["api"], ipc.API_VERSION)

    async def test_backlogged_subscriber_cannot_block_another_subscriber(self):
        slow = Mock()
        slow.is_closing.return_value = False
        slow.transport.get_write_buffer_size.return_value = MODULE["MAX_EVENT_BACKLOG"]
        self.writer.is_closing.return_value = False
        self.writer.transport.get_write_buffer_size.return_value = 0
        self.core.subscribers = {slow: {"theme"}, self.writer: {"theme"}}

        await self.core.emit("theme", "theme.changed", {"id": "mono"})

        slow.transport.abort.assert_called_once_with()
        self.assertNotIn(slow, self.core.subscribers)
        message = json.loads(self.writer.write.call_args.args[0])
        self.assertEqual(message["data"], {"id": "mono"})
