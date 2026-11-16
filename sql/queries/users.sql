-- queries/users.sql

--! insert_user
INSERT INTO users (first_name, last_name)
VALUES (:first_name, :last_name);

--! list_users_by_id_asc
SELECT id, first_name, last_name FROM users
WHERE strpos(lower(first_name), lower(:filter_first_name::text)) > 0
  AND strpos(lower(last_name), lower(:filter_last_name::text)) > 0
  AND (NOT :has_after::boolean OR id > :after_id::uuid)
ORDER BY id ASC
LIMIT :page_limit::bigint;

--! list_users_by_id_desc
SELECT id, first_name, last_name FROM users
WHERE strpos(lower(first_name), lower(:filter_first_name::text)) > 0
  AND strpos(lower(last_name), lower(:filter_last_name::text)) > 0
  AND (NOT :has_after::boolean OR id < :after_id::uuid)
ORDER BY id DESC
LIMIT :page_limit::bigint;

--! list_users_by_first_name_asc
SELECT id, first_name, last_name FROM users
WHERE strpos(lower(first_name), lower(:filter_first_name::text)) > 0
  AND strpos(lower(last_name), lower(:filter_last_name::text)) > 0
  AND (NOT :has_after::boolean OR (first_name, id) > (:after_value::text, :after_id::uuid))
ORDER BY first_name ASC, id ASC
LIMIT :page_limit::bigint;

--! list_users_by_first_name_desc
SELECT id, first_name, last_name FROM users
WHERE strpos(lower(first_name), lower(:filter_first_name::text)) > 0
  AND strpos(lower(last_name), lower(:filter_last_name::text)) > 0
  AND (NOT :has_after::boolean OR (first_name, id) < (:after_value::text, :after_id::uuid))
ORDER BY first_name DESC, id DESC
LIMIT :page_limit::bigint;

--! list_users_by_last_name_asc
SELECT id, first_name, last_name FROM users
WHERE strpos(lower(first_name), lower(:filter_first_name::text)) > 0
  AND strpos(lower(last_name), lower(:filter_last_name::text)) > 0
  AND (NOT :has_after::boolean OR (last_name, id) > (:after_value::text, :after_id::uuid))
ORDER BY last_name ASC, id ASC
LIMIT :page_limit::bigint;

--! list_users_by_last_name_desc
SELECT id, first_name, last_name FROM users
WHERE strpos(lower(first_name), lower(:filter_first_name::text)) > 0
  AND strpos(lower(last_name), lower(:filter_last_name::text)) > 0
  AND (NOT :has_after::boolean OR (last_name, id) < (:after_value::text, :after_id::uuid))
ORDER BY last_name DESC, id DESC
LIMIT :page_limit::bigint;

--! get_user_by_id
SELECT id, first_name, last_name
FROM users
WHERE id = :id;

--! delete_user_by_id
DELETE FROM users
WHERE id = :id;

--! get_user_by_identity
SELECT id, email, first_name, last_name
FROM users
WHERE auth_issuer = :issuer AND auth_subject = :subject
  AND email IS NOT NULL;

--! provision_user_by_identity
-- El conflicto solo conserva el vínculo; nunca sobrescribe el perfil existente.
-- RETURNING obtiene también el usuario ganador de un alta concurrente.
INSERT INTO users (first_name, last_name, email, auth_issuer, auth_subject)
VALUES (:name, '', :email, :issuer, :subject)
ON CONFLICT (auth_issuer, auth_subject)
DO UPDATE SET auth_subject = EXCLUDED.auth_subject
RETURNING id, email, first_name, last_name;
