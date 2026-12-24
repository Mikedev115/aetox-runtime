"""Runs one job. Imports what argv names, says so, then waits for the job on stdin.

The parent reads stdout: its first line is this file's answer, all after it is the job's."""
import sys


def boot():
    import atexit, importlib, json, os, threading, traceback, types
    out, src = sys.stdout, sys.stdin.buffer
    try:
        for name in sys.argv[1:]:
            importlib.import_module(name)
    except BaseException as e:
        out.write(json.dumps({'ready': False, 'error': f'{type(e).__name__}: {e}'}) + '\n'); out.flush()
        os._exit(3)
    out.write('{"ready":true}\n'); out.flush()
    line = src.readline()
    if not line:                                        # the parent has no job for this process
        os._exit(0)
    job = json.loads(line)
    name = job['name']
    main = types.ModuleType('__main__')
    main.__file__ = name
    main.__builtins__ = __builtins__
    sys.modules['__main__'] = main
    sys.argv = [name, *job['argv']]
    code = 0
    try:
        import linecache
        linecache.cache[name] = (len(job['code']), None, job['code'].splitlines(True), name)     # tracebacks show the line
        exec(compile(job['code'], name, 'exec', dont_inherit=True), main.__dict__)
    except SystemExit as e:
        code = e.code
        if code is None:
            code = 0
        elif not isinstance(code, int):
            print(code, file=sys.stderr)
            code = 1
    except BaseException as e:
        tb = e.__traceback__
        while tb and tb.tb_frame.f_code.co_filename == __file__:
            tb = tb.tb_next
        traceback.print_exception(type(e), e, tb)
        code = 1
    # What the interpreter does at its end, without tearing every module down.
    try:
        threading._shutdown()
        atexit._run_exitfuncs()
    finally:
        for f in (sys.stdout, sys.stderr):
            try:
                f.flush()
            except (OSError, ValueError, AttributeError):
                pass
        os._exit(code if -2**31 <= code < 2**31 else 1)


boot()
