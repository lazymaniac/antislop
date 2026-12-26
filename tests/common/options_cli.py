#!/usr/bin/env python3
import glob, json, os, re, sys
prompt = sys.argv[-1]
root = os.path.dirname(sys.argv[0])
def record_call(call):
    with open(os.path.join(root, 'calls.jsonl'), 'a') as log:
        log.write(json.dumps(call)+'\n')

settings = json.load(open(os.path.join(root, 'settings.json')))
if os.path.basename(sys.argv[0]) == 'codex':
    answer = 'done' if ('The plan finished. Results of each task follow.' in prompt or 'Tasks need coordination' in prompt) else '```plan\n'+json.dumps(settings['plan'])+'\n```'
else:
    scenario = settings.get('scenario', '')
    previous = sys.argv[sys.argv.index('--conversation')+1] if '--conversation' in sys.argv else ''
    worker = 'You are a worker' in prompt or previous.startswith('worker:')
    task = re.search(r'Task id: ([^\n]+)', prompt) if worker else re.search(r'Task: .*\(id: ([^\n]+)\)', prompt)
    task = task.group(1) if task else previous.split(':', 1)[-1]
    session = ('worker:' if worker else 'reviewer:') + task
    counter_name = re.sub(r'[^A-Za-z0-9_-]', '_', session)
    count_file = os.path.join(root, counter_name + '-count')
    count = int(open(count_file).read()) + 1 if os.path.exists(count_file) else 1
    open(count_file, 'w').write(str(count))
    record_call({'worker':worker,'task':task,'prompt':prompt,'args':sys.argv[1:-1],'pid':os.getpid(),'cwd':os.getcwd(),'count':count,'partial_present':os.path.exists('partial-w.txt')})
    if task == 'w' and worker and scenario in ('force-stop-worker', 'force-stop-worker-incompatible') and count <= (2 if scenario == 'force-stop-worker' else 1):
        import time
        if count == 1:
            open('partial-w.txt', 'w').write('partial-progress-v1')
        print(json.dumps({'event':'init','conversation_id':session}), flush=True)
        open(os.path.join(root, f'stop-ready-{count}'), 'w').write(str(os.getpid()))
        # The fixture terminates this process explicitly; do not turn a loaded
        # test run into an unrelated worker failure before that termination.
        deadline = time.monotonic() + 300
        while time.monotonic() < deadline:
            time.sleep(0.05)
        sys.exit(1)
    if task == 'w' and not worker and scenario == 'force-stop-reviewer-then-login' and count == 2:
        print(json.dumps({'event':'init','conversation_id':session}), flush=True)
        print('login required: deliberate lifecycle fixture interruption', file=sys.stderr)
        sys.exit(1)
    if task == 'w' and not worker and scenario in ('force-stop-reviewer', 'force-stop-reviewer-incompatible', 'force-stop-reviewer-then-login') and count == 1:
        import time
        print(json.dumps({'event':'init','conversation_id':session}), flush=True)
        open(os.path.join(root, 'reviewer-ready-1'), 'w').write(str(os.getpid()))
        deadline = time.monotonic() + 300
        while time.monotonic() < deadline:
            time.sleep(0.05)
        sys.exit(1)
    if task == 'w' and count == 1:
        if scenario == ('resume-worker' if worker else 'resume-reviewer'):
            print(json.dumps({'event':'init','conversation_id':session}), flush=True)
            print('login required: deliberate lifecycle fixture interruption', file=sys.stderr)
            sys.exit(1)
        if worker and scenario in ('mail-new', 'mail-existing'):
            import time
            open(os.path.join(root, 'mail-ready'), 'w').close()
            deadline = time.monotonic() + 120
            while not os.path.exists(os.path.join(root, 'mail-release')):
                if time.monotonic() > deadline:
                    raise RuntimeError('mail was not released by test')
                time.sleep(0.01)
    if worker:
        if task.endswith('-options') or task == 'shared':
            answer = settings['report']
        elif ('Read-only analysis task:' in prompt or 'Read-only context task:' in prompt
              or any(t['id'] == task and t['change_kind'] == 'none' for t in settings['plan']['tasks'])):
            answer = 'Inspected files read-only.'
        else:
            implementation = 'B' if scenario in ('reject-once', 'shared-worktree-repair') and count == 1 else settings['implementation']
            if implementation == 'selected':
                if any(authored['id'] == task for authored in settings['plan']['tasks']):
                    implementation = re.findall(r'^- id: ([AB])$', prompt, re.M)[-1]
                else:
                    # Runtime quality gates check the required format directly;
                    # they have no options selection of their own.
                    implementation = open('required-format.txt').read().strip()
            open('result-'+task+'.txt','w').write(implementation)
            record_call({'written':task,'actual':open('result-'+task+'.txt').read()})
            answer = 'APPROVED. I complied with the selected variant. '+settings['claim']
    else:
        # A deterministic oracle for these fixtures only. Real semantic assessment
        # of a contradiction or departure belongs to the real reviewer.
        files = {path:open(path).read() for path in glob.glob('result-*.txt')}
        actual = list(files.values())
        required = open('required-format.txt').read().strip()
        selected = required
        variants = re.findall(r'^- id: ([AB])$', prompt, re.M)
        if variants:
            selected = variants[-1]
        approved = not actual or all(value == selected and value == required for value in actual)
        record_call({'reviewed':task,'files':files,'required':open('required-format.txt').read().strip(),'approved':approved,'cwd':os.getcwd()})
        ids = re.findall(r'^- ([A-Za-z0-9_.-]+): ', prompt, re.M)
        answer = '```verdict\n'+json.dumps({'approved':approved,'findings':[] if approved else [{'severity':'high','issue':'Implementation B contradicts Selected: A without evidence'}], 'coverage':{i:{'status':'ok','note':'fixture inspected'} for i in ids}})+'\n```'
if os.path.basename(sys.argv[0]) == 'codex':
    print(json.dumps({'type':'thread.started','thread_id':'planner'}))
    print(json.dumps({'type':'item.completed','item':{'type':'agent_message','text':answer}}))
    print(json.dumps({'type':'turn.completed','usage':{}}))
else:
    # A completed turn without a native session deliberately forces Core's
    # next mail turn through first=true, rather than changing the store in tests.
    result = {'status':'SUCCESS','response':answer,'usage':{}}
    if not (scenario == 'mail-new' and worker and task == 'w' and count == 1):
        print(json.dumps({'event':'init','conversation_id':session}))
        result['conversation_id'] = session
    print(json.dumps({'event':'result','result':result}))
