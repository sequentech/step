-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
-- SPDX-License-Identifier: AGPL-3.0-only

-- Before configuration versions carried their Post, a Post's
-- approve-configuration request had no election_id and so no
-- permission_label (its scope key, `|||<post>`, still names the Post).
-- Signing, reading and the signer counts gate on permission_label, so such a
-- request was open to every configuration signer of the event, of any Post.
-- Give it its Post's label, as a request created today gets.
--
-- Only permission_label changes: election_id is part of the signed canonical
-- payload and of the scope key, so it stays as it was signed. The label is
-- not signed, and no trigger watches it. Event-level requests (`|||event`)
-- match no Post and stay unlabelled.
UPDATE sequent_backend.signing_request AS request
   SET permission_label = post.permission_label
  FROM sequent_backend.election AS post
 WHERE request.action = 'approve-configuration'
   AND request.election_id IS NULL
   AND request.permission_label IS NULL
   AND post.permission_label IS NOT NULL
   AND post.tenant_id = request.tenant_id
   AND post.election_event_id = request.election_event_id
   AND request.scope_key = '|||' || post.id::text;
