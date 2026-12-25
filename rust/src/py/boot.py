"""Runs one job. argv: folders of packages, modules to import, modules to try, each list joined by a newline. Imports these, says so, then waits for the job on stdin.

The parent reads stdout: its first line is this file's answer, all after it is the job's.
Whatever is imported here is paid for by every job, so nothing is but os, which is there."""
import os, sys


def boot():
    def reach(folders):
        for p in folders:
            if p not in sys.path:
                sys.path.append(p)
                for f in os.listdir(p):                 # what a package leaves in a .pth, as site does it
                    if f.endswith('.pth'):
                        import site
                        site.addpackage(p, f, None)

    def say(ok, why=''):
        out.write(('ready' if ok else 'failed ' + ' '.join(why.split())) + '\n'); out.flush()

    out, src = sys.stdout, sys.stdin.buffer
    if sys.flags.no_site:                               # Linux: what else site gives a program, and the stack of the main thread
        import resource, site
        site.setquit(); site.setcopyright(); site.sethelper()
        hard = resource.getrlimit(resource.RLIMIT_STACK)[1]
        resource.setrlimit(resource.RLIMIT_STACK, (8 << 20 if hard == resource.RLIM_INFINITY else min(hard, 8 << 20), hard))
    path, preload, guess = (a.split('\n') if a else [] for a in sys.argv[1:4])
    try:
        sys.path[:] = [p for p in sys.path if not p.endswith('site-packages')]
        reach(path)
        for name in preload:
            __import__(name)
        for name in guess:                              # what the last jobs imported; the job itself says it if one fails
            import io
            sys.stdout = io.StringIO()
            try:
                __import__(name)
            except BaseException:
                pass
            finally:
                sys.stdout = out
    except BaseException as e:
        say(False, f'{type(e).__name__}: {e}')
        os._exit(3)
    say(True)
    # The job: a line with the sizes, then name, code, folders and arguments.
    sizes = src.readline().split()
    if not sizes:                                       # the parent has no job for this process
        os._exit(0)
    name, code, folders, *argv = (src.read(int(n)).decode('utf-8', 'surrogatepass') for n in sizes)
    reach(folders.split('\n') if folders else [])
    main = type(sys)('__main__')
    main.__file__ = name
    main.__builtins__ = __builtins__
    sys.modules['__main__'] = main
    sys.argv = [name, *argv]
    status = 0
    try:
        exec(compile(code, name, 'exec', dont_inherit=True), main.__dict__)
    except SystemExit as e:
        status = e.code
        if status is None:
            status = 0
        elif not isinstance(status, int):
            print(status, file=sys.stderr)
            status = 1
    except BaseException as e:
        import linecache, traceback
        linecache.cache[name] = (len(code), None, code.splitlines(True), name)     # the traceback shows the line
        tb = e.__traceback__
        while tb and tb.tb_frame.f_code.co_filename == __file__:
            tb = tb.tb_next
        traceback.print_exception(type(e), e, tb)
        status = 1
    # What the interpreter does at its end, without tearing every module down.
    try:
        if 'threading' in sys.modules:
            sys.modules['threading']._shutdown()
        import atexit
        atexit._run_exitfuncs()
    finally:
        for f in (sys.stdout, sys.stderr):
            try:
                f.flush()
            except (OSError, ValueError, AttributeError):
                pass
        os._exit(status if -2**31 <= status < 2**31 else 1)


boot()
