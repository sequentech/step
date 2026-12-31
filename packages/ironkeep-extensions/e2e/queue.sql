-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
--
-- SPDX-License-Identifier: AGPL-3.0-only

-- As much of the task-queue database as the listener for the electoral log uses, without the extension pgmq.
create schema step_queue;
create table step_queue.installation (environment text not null);
insert into step_queue.installation values ('e2e');
create schema pgmq;
create table pgmq.q_electoral_log_event_queue (
    msg_id bigint generated always as identity primary key,
    read_ct integer not null default 0,
    enqueued_at timestamptz not null default now(),
    vt timestamptz not null default now(),
    message jsonb
);
create function pgmq.send(queue_name text, msg jsonb) returns setof bigint language plpgsql as $$
begin
    if queue_name <> 'electoral_log_event_queue' then
        raise exception 'relation "pgmq.q_%" does not exist', queue_name;
    end if;
    return query insert into pgmq.q_electoral_log_event_queue (message) values (msg) returning msg_id;
end $$;
