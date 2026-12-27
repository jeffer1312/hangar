//! Entrada e aviso esperado por caso; cada linha é um caso do teste de mesmo nome.
pub(super) const SUMMARY: &[&str] = &[
    r##"{"text":null,"out":null}"##,
    r##"{"text":"","out":null}"##,
    r##"{"text":"   ","out":null}"##,
    r##"{"text":"Pronto.","out":"Pronto."}"##,
    r##"{"text":"Feito: **tudo** `ok` [o link](http://x) e _nome_ de snake_case __dunder__ fim","out":"Feito: tudo ok o link e nome de snake_case dunder fim"}"##,
    r##"{"text":"# Título\n\n> citação | tabela","out":"Título  citação  tabela"}"##,
    r##"{"text":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","out":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa…"}"##,
    r##"{"text":"palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra","out":"palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra palavra…"}"##,
    r##"{"text":"x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x fim","out":"x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x…"}"##,
    r##"{"text":"_a b_ c__d e__","out":"a b c__d e"}"##,
];
pub(super) const QUIET: &[&str] = &[
    r##"{"prefs":{},"now":"03:00","out":false}"##,
    r##"{"prefs":{"quiet_hours":{"start":"22:00","end":"07:00"}},"now":"23:30","out":true}"##,
    r##"{"prefs":{"quiet_hours":{"start":"22:00","end":"07:00"}},"now":"06:59","out":true}"##,
    r##"{"prefs":{"quiet_hours":{"start":"22:00","end":"07:00"}},"now":"07:00","out":false}"##,
    r##"{"prefs":{"quiet_hours":{"start":"09:00","end":"18:00"}},"now":"12:00","out":true}"##,
    r##"{"prefs":{"quiet_hours":{"start":"09:00","end":"18:00"}},"now":"18:00","out":false}"##,
    r##"{"prefs":{"quiet_hours":{"start":"09:00","end":"09:00"}},"now":"09:00","out":false}"##,
];
pub(super) const RESET: &[&str] = &[
    r##"{"reset":"3pm","now":"2026-10-23T14:30:00","out":1800.0}"##,
    r##"{"reset":"3:30pm","now":"2026-10-23T14:30:00","out":3600.0}"##,
    r##"{"reset":"12am","now":"2026-10-23T14:30:00","out":34200.0}"##,
    r##"{"reset":"12pm","now":"2026-10-23T14:30:00","out":77400.0}"##,
    r##"{"reset":"15:05","now":"2026-10-23T14:30:00","out":2100.0}"##,
    r##"{"reset":"9","now":"2026-10-23T14:30:00","out":66600.0}"##,
    r##"{"reset":" 7 AM ","now":"2026-10-23T14:30:00","out":59400.0}"##,
    r##"{"reset":"14:30","now":"2026-10-23T14:30:00","out":86400.0}"##,
    r##"{"reset":"25:00","now":"2026-10-23T14:30:00","out":null}"##,
    r##"{"reset":"3:61","now":"2026-10-23T14:30:00","out":null}"##,
    r##"{"reset":"amanhã","now":"2026-10-23T14:30:00","out":null}"##,
    r##"{"reset":"","now":"2026-10-23T14:30:00","out":null}"##,
];
pub(super) const PAYLOADS: &[&str] = &[
    r##"{"case":"awaiting_question","expo":[{"session":"s","title":{"pt":"s","en":"s"},"body":{"pt":"Qual ambiente?","en":"Qual ambiente?"},"list":false}]}"##,
    r##"{"case":"awaiting_default","expo":[{"session":"s","title":{"pt":"s","en":"s"},"body":{"pt":"Aguardando sua resposta","en":"Awaiting your reply"},"list":false}]}"##,
    r##"{"case":"awaiting_coalesced","expo":[{"session":"a, b","title":{"pt":"2 sessões aguardando","en":"2 sessions waiting"},"body":{"pt":"2 sessões aguardando: a, b","en":"2 sessions waiting: a, b"},"list":true}]}"##,
    r##"{"case":"finished_reply","expo":[{"session":"s","title":{"pt":"s","en":"s"},"body":{"pt":"Terminou: Tudo pronto","en":"Finished: Tudo pronto"},"list":false}]}"##,
    r##"{"case":"finished_plain","expo":[{"session":"s","title":{"pt":"s","en":"s"},"body":{"pt":"Terminou","en":"Finished"},"list":false}]}"##,
    r##"{"case":"dead","expo":[{"session":"s","title":{"pt":"s","en":"s"},"body":{"pt":"Caiu","en":"Died"},"list":false}]}"##,
    r##"{"case":"stalled","expo":[{"session":"s","title":{"pt":"s","en":"s"},"body":{"pt":"Pode estar travada","en":"May be stuck"},"list":false}]}"##,
    r##"{"case":"limited_reset","expo":[{"session":"s","title":{"pt":"s","en":"s"},"body":{"pt":"Limite de uso atingido · volta 3pm","en":"Usage limit reached · resets 3pm"},"list":false}]}"##,
    r##"{"case":"limited_plain","expo":[{"session":"s","title":{"pt":"s","en":"s"},"body":{"pt":"Limite de uso atingido","en":"Usage limit reached"},"list":false}]}"##,
];
pub(super) const SCAN: &[&str] = &[
    r##"{"case":"so_resposta","lines":["{\"type\": \"assistant\", \"uuid\": \"a1\", \"timestamp\": \"2026-10-23T12:00:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"Pronto, **feito**.\"}]}}"],"now":1792757400.0,"open":0,"last_reply":"Pronto, **feito**."}"##,
    r##"{"case":"so_resposta","lines":["{\"type\": \"assistant\", \"uuid\": \"a1\", \"timestamp\": \"2026-10-23T12:00:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"Pronto, **feito**.\"}]}}"],"now":1792761000.0,"open":0,"last_reply":"Pronto, **feito**."}"##,
    r##"{"case":"fundo_aberto","lines":["{\"type\": \"assistant\", \"uuid\": \"a1\", \"timestamp\": \"2026-10-23T12:00:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"Pronto, **feito**.\"}]}}","{\"type\": \"assistant\", \"uuid\": \"a2\", \"timestamp\": \"2026-10-23T12:01:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"tool_use\", \"id\": \"tu1\", \"name\": \"Bash\", \"input\": {\"command\": \"sleep 99\", \"run_in_background\": true}}]}}","{\"type\": \"user\", \"uuid\": \"u1\", \"timestamp\": \"2026-10-23T12:01:01.000Z\", \"message\": {\"role\": \"user\", \"content\": [{\"type\": \"tool_result\", \"tool_use_id\": \"tu1\", \"content\": \"Command running in background with ID: bash_7\"}]}}"],"now":1792757400.0,"open":1,"last_reply":"Pronto, **feito**."}"##,
    r##"{"case":"fundo_aberto","lines":["{\"type\": \"assistant\", \"uuid\": \"a1\", \"timestamp\": \"2026-10-23T12:00:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"Pronto, **feito**.\"}]}}","{\"type\": \"assistant\", \"uuid\": \"a2\", \"timestamp\": \"2026-10-23T12:01:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"tool_use\", \"id\": \"tu1\", \"name\": \"Bash\", \"input\": {\"command\": \"sleep 99\", \"run_in_background\": true}}]}}","{\"type\": \"user\", \"uuid\": \"u1\", \"timestamp\": \"2026-10-23T12:01:01.000Z\", \"message\": {\"role\": \"user\", \"content\": [{\"type\": \"tool_result\", \"tool_use_id\": \"tu1\", \"content\": \"Command running in background with ID: bash_7\"}]}}"],"now":1792761000.0,"open":0,"last_reply":"Pronto, **feito**."}"##,
    r##"{"case":"fundo_fechado","lines":["{\"type\": \"assistant\", \"uuid\": \"a1\", \"timestamp\": \"2026-10-23T12:00:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"Pronto, **feito**.\"}]}}","{\"type\": \"assistant\", \"uuid\": \"a2\", \"timestamp\": \"2026-10-23T12:01:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"tool_use\", \"id\": \"tu1\", \"name\": \"Bash\", \"input\": {\"command\": \"sleep 99\", \"run_in_background\": true}}]}}","{\"type\": \"user\", \"uuid\": \"u1\", \"timestamp\": \"2026-10-23T12:01:01.000Z\", \"message\": {\"role\": \"user\", \"content\": [{\"type\": \"tool_result\", \"tool_use_id\": \"tu1\", \"content\": \"Command running in background with ID: bash_7\"}]}}","{\"type\": \"user\", \"uuid\": \"u2\", \"timestamp\": \"2026-10-23T12:05:00.000Z\", \"message\": {\"role\": \"user\", \"content\": \"<task-notification>\\n<task-id>bash_7</task-id>\\n<status>completed</status>\\n<summary>Background command \\\"x\\\" completed</summary>\\n</task-notification>\"}}","{\"type\": \"assistant\", \"uuid\": \"a3\", \"timestamp\": \"2026-10-23T12:06:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"Depois do fundo.\"}]}}"],"now":1792757400.0,"open":0,"last_reply":"Depois do fundo."}"##,
    r##"{"case":"fundo_fechado","lines":["{\"type\": \"assistant\", \"uuid\": \"a1\", \"timestamp\": \"2026-10-23T12:00:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"Pronto, **feito**.\"}]}}","{\"type\": \"assistant\", \"uuid\": \"a2\", \"timestamp\": \"2026-10-23T12:01:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"tool_use\", \"id\": \"tu1\", \"name\": \"Bash\", \"input\": {\"command\": \"sleep 99\", \"run_in_background\": true}}]}}","{\"type\": \"user\", \"uuid\": \"u1\", \"timestamp\": \"2026-10-23T12:01:01.000Z\", \"message\": {\"role\": \"user\", \"content\": [{\"type\": \"tool_result\", \"tool_use_id\": \"tu1\", \"content\": \"Command running in background with ID: bash_7\"}]}}","{\"type\": \"user\", \"uuid\": \"u2\", \"timestamp\": \"2026-10-23T12:05:00.000Z\", \"message\": {\"role\": \"user\", \"content\": \"<task-notification>\\n<task-id>bash_7</task-id>\\n<status>completed</status>\\n<summary>Background command \\\"x\\\" completed</summary>\\n</task-notification>\"}}","{\"type\": \"assistant\", \"uuid\": \"a3\", \"timestamp\": \"2026-10-23T12:06:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"Depois do fundo.\"}]}}"],"now":1792761000.0,"open":0,"last_reply":"Depois do fundo."}"##,
    r##"{"case":"aviso_parcial_nao_fecha","lines":["{\"type\": \"assistant\", \"uuid\": \"a1\", \"timestamp\": \"2026-10-23T12:00:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"Pronto, **feito**.\"}]}}","{\"type\": \"assistant\", \"uuid\": \"a2\", \"timestamp\": \"2026-10-23T12:01:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"tool_use\", \"id\": \"tu1\", \"name\": \"Bash\", \"input\": {\"command\": \"sleep 99\", \"run_in_background\": true}}]}}","{\"type\": \"user\", \"uuid\": \"u1\", \"timestamp\": \"2026-10-23T12:01:01.000Z\", \"message\": {\"role\": \"user\", \"content\": [{\"type\": \"tool_result\", \"tool_use_id\": \"tu1\", \"content\": \"Command running in background with ID: bash_7\"}]}}","{\"type\": \"user\", \"uuid\": \"u3\", \"timestamp\": \"2026-10-23T12:05:00.000Z\", \"message\": {\"role\": \"user\", \"content\": \"<task-notification>\\n<task-id>bash_7</task-id>\\n<status>completed</status>\\n<summary>Agent \\\"x\\\" is waiting on its own background work</summary>\\n</task-notification>\"}}"],"now":1792757400.0,"open":1,"last_reply":"Pronto, **feito**."}"##,
    r##"{"case":"aviso_parcial_nao_fecha","lines":["{\"type\": \"assistant\", \"uuid\": \"a1\", \"timestamp\": \"2026-10-23T12:00:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"text\", \"text\": \"Pronto, **feito**.\"}]}}","{\"type\": \"assistant\", \"uuid\": \"a2\", \"timestamp\": \"2026-10-23T12:01:00.000Z\", \"message\": {\"role\": \"assistant\", \"content\": [{\"type\": \"tool_use\", \"id\": \"tu1\", \"name\": \"Bash\", \"input\": {\"command\": \"sleep 99\", \"run_in_background\": true}}]}}","{\"type\": \"user\", \"uuid\": \"u1\", \"timestamp\": \"2026-10-23T12:01:01.000Z\", \"message\": {\"role\": \"user\", \"content\": [{\"type\": \"tool_result\", \"tool_use_id\": \"tu1\", \"content\": \"Command running in background with ID: bash_7\"}]}}","{\"type\": \"user\", \"uuid\": \"u3\", \"timestamp\": \"2026-10-23T12:05:00.000Z\", \"message\": {\"role\": \"user\", \"content\": \"<task-notification>\\n<task-id>bash_7</task-id>\\n<status>completed</status>\\n<summary>Agent \\\"x\\\" is waiting on its own background work</summary>\\n</task-notification>\"}}"],"now":1792761000.0,"open":0,"last_reply":"Pronto, **feito**."}"##,
    r##"{"case":"vazio","lines":[],"now":1792757400.0,"open":0,"last_reply":null}"##,
    r##"{"case":"vazio","lines":[],"now":1792761000.0,"open":0,"last_reply":null}"##,
];
pub(super) const SWEEP: &[&str] = &[
    r##"{"case":"morre_e_volta","notify_dead":true,"steps":[["a","b"],["a"],["a"],["a","b"],["a"]],"notices":[[],[["notify_dead","b"]],[],[],[["notify_dead","b"]]]}"##,
    r##"{"case":"morte_sem_aviso","notify_dead":false,"steps":[["a"],[]],"notices":[[],[]]}"##,
    r##"{"case":"travada_uma_vez","notify_dead":true,"steps":[["a"],["a:stalled"],["a:stalled"],["a"],["a:stalled"]],"notices":[[],[["notify_stalled","a"]],[],[],[["notify_stalled","a"]]]}"##,
    r##"{"case":"limite_uma_vez","notify_dead":true,"steps":[["a:limited=3pm"],["a:limited=3pm"],["a"],["a:limited"]],"notices":[[["notify_limited","a","3pm"]],[],[],[["notify_limited","a",null]]]}"##,
    r##"{"case":"orquestrador_fora","notify_dead":true,"steps":[["o:orq","a"],["a"]],"notices":[[],[]]}"##,
];
pub(super) const SERIES: &[&str] = &[
    r##"{"case":"turno_unico","steps":[["working",100],["idle",160]],"started":[100,100]}"##,
    r##"{"case":"continua_a_serie","steps":[["working",100],["idle",160],["working",200],["idle",300]],"started":[100,100,100,100]}"##,
    r##"{"case":"parada_longa_abre_nova","steps":[["working",100],["idle",160],["working",1961]],"started":[100,100,1961]}"##,
    r##"{"case":"morte_limpa","steps":[["working",100],["dead",120],["working",130]],"started":[100,null,130]}"##,
];
