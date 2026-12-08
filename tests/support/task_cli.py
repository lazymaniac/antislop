# TASK_FIXTURE_PROTOCOL
import re as _lr, os as _lo, uuid as _lu
_fixture_prompt = prompt
_fixture_json = json.dumps
def _fixture_tool(name, **arguments):
    import urllib.request as _fixture_http
    if name != 'current_turn':
        arguments['turn'] = _lo.environ['FIXTURE_TURN']
    body = {'jsonrpc':'2.0','id':32,'method':'tools/call','params':{'name':name,'arguments':arguments}}
    request = _fixture_http.Request(_lo.environ['ANTISLOP_MCP_URL'], _fixture_json(body).encode(), {'Authorization':'Bearer '+_lo.environ['ANTISLOP_MCP_TOKEN'],'Content-Type':'application/json'})
    result = json.load(_fixture_http.urlopen(request, timeout=30))['result']
    assert not result.get('isError'), result
    return json.loads(result['content'][0]['text'])
def _fixture_emit(answer):
    session = str(_lu.uuid4())
    if _lo.path.basename(sys.argv[0]) == 'codex':
        print(_fixture_json({'type':'thread.started','thread_id':session}))
        print(_fixture_json({'type':'item.completed','item':{'type':'agent_message','text':answer}}))
        print(_fixture_json({'type':'turn.completed','usage':{}}))
    else:
        print(_fixture_json({'event':'init','conversation_id':session}))
        print(_fixture_json({'event':'result','result':{'conversation_id':session,'status':'SUCCESS','response':answer,'usage':{}}}))
    sys.exit(0)
def _fixture_block(tag, value):
    return '```' + tag + '\n' + _fixture_json(value) + '\n```'
def _fixture_audit_response(answer):
    if 'finish_turn.audit_response' not in _fixture_prompt:
        return answer
    if _lr.search(r'^```(?:audit_response|question)\s*$', answer, _lr.M):
        return answer
    reference = _lr.search(r'^Audit reference: (audit:[0-9]+)\.', _fixture_prompt, _lr.M)
    if not reference:
        return answer
    findings = _fixture_tool('read_audit', audit_ref=reference.group(1))['verdict']['findings']
    dispositions = [{'id': number, 'status': 'blocked', 'reason': 'The fixture reported the audit gap.'}
                    for number in range(1, len(findings or []) + 1)]
    return answer.rstrip() + '\n\n' + _fixture_block('audit_response', {'audit_ref': reference.group(1), 'findings': dispositions})
def _fixture_answer(answer):
    answer = _fixture_audit_response(answer)
    match = _lr.search(r'```plan\s*\n(.*?)\n```',answer,_lr.S)
    if match:
        payload = json.loads(match.group(1))
        for task in payload['tasks']:
            task.setdefault('acceptance_criteria',[{'id':'C1','text':task['goal']}])
        if (('- team: feature' in _fixture_prompt or 'Team: feature' in _fixture_prompt or 'feature pipeline is missing delivery' in _fixture_prompt)
                and any(t.get('change_kind') == 'code' for t in payload['tasks'])
                and not any(t.get('kind') == 'delivery' for t in payload['tasks'])):
            deps = ['integration-gate'] + [t['id'] for t in payload['tasks'] if t.get('change_kind') != 'code']
            payload['tasks'].append({
                'id': 'delivery', 'title': 'Feature Delivery', 'kind': 'delivery', 'change_kind': 'none',
                'goal': 'Summarize the delivered changes and checks.', 'depends_on': deps,
                'acceptance_criteria': [{'id': 'C1', 'text': 'The delivered changes and checks are summarized'}],
            })
        return answer[:match.start()] + _fixture_block('plan',payload) + answer[match.end():]
    return answer
def _fixture_dumps(value,*args,**kwargs):
    if isinstance(value,dict):
        if value.get('type')=='item.completed' and value.get('item',{}).get('type')=='agent_message':
            value['item']['text']=_fixture_answer(value['item']['text'])
        if value.get('event')=='result' and isinstance(value.get('result'),dict):
            if isinstance(value['result'].get('response'),str): value['result']['response']=_fixture_answer(value['result']['response'])
    return _fixture_json(value,*args,**kwargs)
json.dumps = _fixture_dumps

def _fixture_contract(task):
    """Read the reviewed contract through MCP instead of scraping prompt graphs."""
    args = {'task':task}
    text = ''
    while True:
        page = _fixture_tool('read_task_contract', **args)
        text += page['text']
        if page['complete']:
            break
        args['cursor'] = page['cursor']
    fields = list(_lr.finditer(r'^- ([a-z_]+):(?: ([^\n]*))?\n', text, _lr.M))
    contract = {}
    for index, match in enumerate(fields):
        key, value = match.groups()
        tail = text[match.end():fields[index+1].start() if index+1<len(fields) else len(text)]
        if key in ('depends_on','outputs'):
            value = _lr.findall(r'^  - (.*)$', tail, _lr.M)
        elif key in ('acceptance_criteria','result_inputs'):
            value = [dict(_lr.findall(r'^    - ([a-z_]+): (.*)$', entry, _lr.M)) for entry in tail.split('  - Entry:\n')[1:]]
        elif key == 'reviewer':
            continue
        elif key in ('deferred','quality_gate','integration_batch'):
            value = value == 'true'
        elif key in ('checkout_name','options_for','delivery','section','summary') and value == 'none':
            value = None
        elif tail:
            value = (value or '') + '\n' + '\n'.join(line.removeprefix('  ') for line in tail.rstrip('\n').splitlines())
        contract[key] = value
    return contract
