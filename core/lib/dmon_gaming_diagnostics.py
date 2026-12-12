"""Local diagnostics for the graphical Gaming Hub."""
from contextlib import contextmanager
import faulthandler
import logging
from logging.handlers import RotatingFileHandler
from pathlib import Path
import sys
import threading


@contextmanager
def session_log(directory: Path):
    logger = logging.getLogger("dmon.gaming")
    try:
        directory.mkdir(parents=True, exist_ok=True)
        logfile = directory / "gaming.log"
        logfile.touch(mode=0o600, exist_ok=True)
        handler = RotatingFileHandler(logfile, maxBytes=256_000, backupCount=2, encoding="utf-8")
        faults = directory / "gaming-crash.log"
        faults.touch(mode=0o600, exist_ok=True)
        stream = faults.open("a", encoding="utf-8")
    except OSError as error:
        print(f"dmon gaming: diagnostics unavailable ({error})", file=sys.stderr)
        yield
        return

    handler.setFormatter(logging.Formatter("%(asctime)s %(levelname)s [%(process)d] %(message)s"))
    logger.addHandler(handler)
    logger.setLevel(logging.INFO)
    previous_hook, previous_thread_hook = sys.excepthook, threading.excepthook

    def report(kind, value, traceback):
        logger.error("Unhandled exception", exc_info=(kind, value, traceback))
        previous_hook(kind, value, traceback)

    def report_thread(args):
        logger.error("Unhandled worker exception", exc_info=(args.exc_type, args.exc_value, args.exc_traceback))
        previous_thread_hook(args)

    sys.excepthook, threading.excepthook = report, report_thread
    faulthandler.enable(file=stream, all_threads=True)
    logger.info("Gaming Hub starting")
    try:
        yield
    except Exception:
        logger.exception("Gaming Hub failed during startup or shutdown")
        raise
    finally:
        logger.info("Gaming Hub exited")
        sys.excepthook, threading.excepthook = previous_hook, previous_thread_hook
        faulthandler.disable()
        stream.close()
        logger.removeHandler(handler)
        handler.close()
