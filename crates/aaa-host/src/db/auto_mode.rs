//! 할 일·thread별 auto mode. 할 일 내용의 정본은 Markdown이지만 이 값은 승인이라 host DB만 쓴다(파일 직접 편집으로 켜지 않는다).
//! 행이 없으면 off다. 끈 값도 누가·언제 껐는지 남기려고 행을 지우지 않는다.
//! 옛 `task_auto_merge` 표의 값은 승격하지 않는다(사용자 답 q-6449 2A: 모두 off에서 시작).
use super::*;

pub(crate) struct ThreadAutoModeWrite<'a> {
    pub project: &'a str,
    pub target: &'a str,
    pub clear_alias: Option<&'a str>,
    pub on: bool,
    pub actor: &'a str,
    pub user_request: Option<&'a str>,
    pub log: Option<&'a crate::task_edit::Record>,
}

impl Db {
    pub(crate) fn thread_auto_mode(&self, project: &str, target: &str) -> Result<bool> {
        Ok(self
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT on_ FROM task_auto_mode WHERE project=?1 AND target=?2", params![project, target], |r| {
                r.get::<_, bool>(0)
            })
            .optional()?
            .unwrap_or(false))
    }

    /// 켜진 대상 키 전부(할 일 ULID 또는 `thread:<id>`)
    pub(crate) fn thread_auto_mode_on(&self, project: &str) -> Result<std::collections::HashSet<String>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT target FROM task_auto_mode WHERE project=?1 AND on_=1")?;
        let rows = st.query_map(params![project], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// 값을 쓰고 할 일 기록(있으면)을 같은 transaction에 남긴다. 값이 같으면 아무것도 쓰지 않고 false.
    /// `clear_alias`가 있으면(할 일에 연결된 thread의 옛 단독 키 `thread:<id>`) 함께 지워 단일 정본을 유지한다.
    pub(crate) fn thread_auto_mode_set(&self, w: &ThreadAutoModeWrite<'_>) -> Result<bool> {
        let ThreadAutoModeWrite { project, target, clear_alias, on, actor, user_request, log } = *w;
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        let cur = tx
            .query_row("SELECT on_ FROM task_auto_mode WHERE project=?1 AND target=?2", params![project, target], |r| {
                r.get::<_, bool>(0)
            })
            .optional()?
            .unwrap_or(false);
        let alias_cur = match clear_alias {
            Some(alias) if alias != target => tx
                .query_row(
                    "SELECT on_ FROM task_auto_mode WHERE project=?1 AND target=?2",
                    params![project, alias],
                    |r| r.get::<_, bool>(0),
                )
                .optional()?
                .unwrap_or(false),
            _ => false,
        };
        if let Some(alias) = clear_alias
            && alias != target
        {
            tx.execute("DELETE FROM task_auto_mode WHERE project=?1 AND target=?2", params![project, alias])?;
        }
        let effective = cur || alias_cur;
        if effective == on && cur == on {
            tx.commit()?;
            return Ok(false);
        }
        let now = aaa_common::util::now_ms() as i64;
        tx.execute(
            "INSERT INTO task_auto_mode(project,target,on_,actor,user_request,at_ms) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(project,target) DO UPDATE SET on_=?3,actor=?4,user_request=?5,at_ms=?6",
            params![project, target, on, actor, user_request, now],
        )?;
        let changed = effective != on;
        if changed && let Some(log) = log {
            let log_actor = match user_request {
                Some(reason) => format!("{actor} (사용자 지시: {reason})"),
                None => actor.to_string(),
            };
            tx.execute(
                "INSERT INTO task_log(project,at_ms,actor,action,list,from_list,title,before,after,thread)
                 VALUES(?1,?2,?3,?4,?5,NULL,?6,?7,?8,?9)",
                params![
                    project,
                    now,
                    log_actor,
                    log.action.as_str(),
                    log.list,
                    log.title,
                    log.before,
                    log.after,
                    log.thread
                ],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }
}
