-- queries/users.sql
--
-- Listados con búsqueda híbrida (plantilla de wx_api::guides::pagination): recorren el
-- índice ordenado con un presupuesto de filas y, si no llenan la página, usan el índice de
-- trigramas. Los patrones llegan escapados desde wx_api::database::contains_pattern.

--! insert_user
INSERT INTO users (first_name, last_name)
VALUES (:first_name, :last_name);

--! list_users_by_id_asc
WITH scanned AS NOT MATERIALIZED (
    SELECT * FROM (
        (SELECT id, first_name, last_name FROM users
         WHERE :has_after::boolean AND id > :after_id::uuid
         ORDER BY id ASC LIMIT :scan_budget::bigint)
        UNION ALL
        (SELECT id, first_name, last_name FROM users
         WHERE NOT :has_after::boolean
         ORDER BY id ASC LIMIT :scan_budget::bigint)
    ) s
),
fast AS MATERIALIZED (
    SELECT * FROM scanned
    WHERE first_name ILIKE :first_name_pattern::text AND last_name ILIKE :last_name_pattern::text
    ORDER BY id ASC LIMIT :page_limit::bigint
),
decision AS MATERIALIZED (
    SELECT (SELECT count(*) FROM fast) < :page_limit::bigint
       AND (SELECT count(*) FROM scanned) = :scan_budget::bigint AS fallback
),
matches AS MATERIALIZED (
    SELECT id, first_name, last_name FROM users
    WHERE (first_name || ' ' || last_name) ILIKE :first_name_pattern::text
      AND (first_name || ' ' || last_name) ILIKE :last_name_pattern::text
      AND first_name ILIKE :first_name_pattern::text
      AND last_name ILIKE :last_name_pattern::text
)
SELECT id, first_name, last_name FROM (
    (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision))
    UNION ALL
    (SELECT * FROM matches
     WHERE (SELECT fallback FROM decision)
       AND (NOT :has_after::boolean OR id > :after_id::uuid)
     ORDER BY id ASC LIMIT :page_limit::bigint)
) page
ORDER BY id ASC;

--! list_users_by_id_desc
WITH scanned AS NOT MATERIALIZED (
    SELECT * FROM (
        (SELECT id, first_name, last_name FROM users
         WHERE :has_after::boolean AND id < :after_id::uuid
         ORDER BY id DESC LIMIT :scan_budget::bigint)
        UNION ALL
        (SELECT id, first_name, last_name FROM users
         WHERE NOT :has_after::boolean
         ORDER BY id DESC LIMIT :scan_budget::bigint)
    ) s
),
fast AS MATERIALIZED (
    SELECT * FROM scanned
    WHERE first_name ILIKE :first_name_pattern::text AND last_name ILIKE :last_name_pattern::text
    ORDER BY id DESC LIMIT :page_limit::bigint
),
decision AS MATERIALIZED (
    SELECT (SELECT count(*) FROM fast) < :page_limit::bigint
       AND (SELECT count(*) FROM scanned) = :scan_budget::bigint AS fallback
),
matches AS MATERIALIZED (
    SELECT id, first_name, last_name FROM users
    WHERE (first_name || ' ' || last_name) ILIKE :first_name_pattern::text
      AND (first_name || ' ' || last_name) ILIKE :last_name_pattern::text
      AND first_name ILIKE :first_name_pattern::text
      AND last_name ILIKE :last_name_pattern::text
)
SELECT id, first_name, last_name FROM (
    (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision))
    UNION ALL
    (SELECT * FROM matches
     WHERE (SELECT fallback FROM decision)
       AND (NOT :has_after::boolean OR id < :after_id::uuid)
     ORDER BY id DESC LIMIT :page_limit::bigint)
) page
ORDER BY id DESC;

--! list_users_by_first_name_asc
WITH scanned AS NOT MATERIALIZED (
    SELECT * FROM (
        (SELECT id, first_name, last_name FROM users
         WHERE :has_after::boolean AND (first_name, id) > (:after_value::text, :after_id::uuid)
         ORDER BY first_name ASC, id ASC LIMIT :scan_budget::bigint)
        UNION ALL
        (SELECT id, first_name, last_name FROM users
         WHERE NOT :has_after::boolean
         ORDER BY first_name ASC, id ASC LIMIT :scan_budget::bigint)
    ) s
),
fast AS MATERIALIZED (
    SELECT * FROM scanned
    WHERE first_name ILIKE :first_name_pattern::text AND last_name ILIKE :last_name_pattern::text
    ORDER BY first_name ASC, id ASC LIMIT :page_limit::bigint
),
decision AS MATERIALIZED (
    SELECT (SELECT count(*) FROM fast) < :page_limit::bigint
       AND (SELECT count(*) FROM scanned) = :scan_budget::bigint AS fallback
),
matches AS MATERIALIZED (
    SELECT id, first_name, last_name FROM users
    WHERE (first_name || ' ' || last_name) ILIKE :first_name_pattern::text
      AND (first_name || ' ' || last_name) ILIKE :last_name_pattern::text
      AND first_name ILIKE :first_name_pattern::text
      AND last_name ILIKE :last_name_pattern::text
)
SELECT id, first_name, last_name FROM (
    (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision))
    UNION ALL
    (SELECT * FROM matches
     WHERE (SELECT fallback FROM decision)
       AND (NOT :has_after::boolean OR (first_name, id) > (:after_value::text, :after_id::uuid))
     ORDER BY first_name ASC, id ASC LIMIT :page_limit::bigint)
) page
ORDER BY first_name ASC, id ASC;

--! list_users_by_first_name_desc
WITH scanned AS NOT MATERIALIZED (
    SELECT * FROM (
        (SELECT id, first_name, last_name FROM users
         WHERE :has_after::boolean AND (first_name, id) < (:after_value::text, :after_id::uuid)
         ORDER BY first_name DESC, id DESC LIMIT :scan_budget::bigint)
        UNION ALL
        (SELECT id, first_name, last_name FROM users
         WHERE NOT :has_after::boolean
         ORDER BY first_name DESC, id DESC LIMIT :scan_budget::bigint)
    ) s
),
fast AS MATERIALIZED (
    SELECT * FROM scanned
    WHERE first_name ILIKE :first_name_pattern::text AND last_name ILIKE :last_name_pattern::text
    ORDER BY first_name DESC, id DESC LIMIT :page_limit::bigint
),
decision AS MATERIALIZED (
    SELECT (SELECT count(*) FROM fast) < :page_limit::bigint
       AND (SELECT count(*) FROM scanned) = :scan_budget::bigint AS fallback
),
matches AS MATERIALIZED (
    SELECT id, first_name, last_name FROM users
    WHERE (first_name || ' ' || last_name) ILIKE :first_name_pattern::text
      AND (first_name || ' ' || last_name) ILIKE :last_name_pattern::text
      AND first_name ILIKE :first_name_pattern::text
      AND last_name ILIKE :last_name_pattern::text
)
SELECT id, first_name, last_name FROM (
    (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision))
    UNION ALL
    (SELECT * FROM matches
     WHERE (SELECT fallback FROM decision)
       AND (NOT :has_after::boolean OR (first_name, id) < (:after_value::text, :after_id::uuid))
     ORDER BY first_name DESC, id DESC LIMIT :page_limit::bigint)
) page
ORDER BY first_name DESC, id DESC;

--! list_users_by_last_name_asc
WITH scanned AS NOT MATERIALIZED (
    SELECT * FROM (
        (SELECT id, first_name, last_name FROM users
         WHERE :has_after::boolean AND (last_name, id) > (:after_value::text, :after_id::uuid)
         ORDER BY last_name ASC, id ASC LIMIT :scan_budget::bigint)
        UNION ALL
        (SELECT id, first_name, last_name FROM users
         WHERE NOT :has_after::boolean
         ORDER BY last_name ASC, id ASC LIMIT :scan_budget::bigint)
    ) s
),
fast AS MATERIALIZED (
    SELECT * FROM scanned
    WHERE first_name ILIKE :first_name_pattern::text AND last_name ILIKE :last_name_pattern::text
    ORDER BY last_name ASC, id ASC LIMIT :page_limit::bigint
),
decision AS MATERIALIZED (
    SELECT (SELECT count(*) FROM fast) < :page_limit::bigint
       AND (SELECT count(*) FROM scanned) = :scan_budget::bigint AS fallback
),
matches AS MATERIALIZED (
    SELECT id, first_name, last_name FROM users
    WHERE (first_name || ' ' || last_name) ILIKE :first_name_pattern::text
      AND (first_name || ' ' || last_name) ILIKE :last_name_pattern::text
      AND first_name ILIKE :first_name_pattern::text
      AND last_name ILIKE :last_name_pattern::text
)
SELECT id, first_name, last_name FROM (
    (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision))
    UNION ALL
    (SELECT * FROM matches
     WHERE (SELECT fallback FROM decision)
       AND (NOT :has_after::boolean OR (last_name, id) > (:after_value::text, :after_id::uuid))
     ORDER BY last_name ASC, id ASC LIMIT :page_limit::bigint)
) page
ORDER BY last_name ASC, id ASC;

--! list_users_by_last_name_desc
WITH scanned AS NOT MATERIALIZED (
    SELECT * FROM (
        (SELECT id, first_name, last_name FROM users
         WHERE :has_after::boolean AND (last_name, id) < (:after_value::text, :after_id::uuid)
         ORDER BY last_name DESC, id DESC LIMIT :scan_budget::bigint)
        UNION ALL
        (SELECT id, first_name, last_name FROM users
         WHERE NOT :has_after::boolean
         ORDER BY last_name DESC, id DESC LIMIT :scan_budget::bigint)
    ) s
),
fast AS MATERIALIZED (
    SELECT * FROM scanned
    WHERE first_name ILIKE :first_name_pattern::text AND last_name ILIKE :last_name_pattern::text
    ORDER BY last_name DESC, id DESC LIMIT :page_limit::bigint
),
decision AS MATERIALIZED (
    SELECT (SELECT count(*) FROM fast) < :page_limit::bigint
       AND (SELECT count(*) FROM scanned) = :scan_budget::bigint AS fallback
),
matches AS MATERIALIZED (
    SELECT id, first_name, last_name FROM users
    WHERE (first_name || ' ' || last_name) ILIKE :first_name_pattern::text
      AND (first_name || ' ' || last_name) ILIKE :last_name_pattern::text
      AND first_name ILIKE :first_name_pattern::text
      AND last_name ILIKE :last_name_pattern::text
)
SELECT id, first_name, last_name FROM (
    (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision))
    UNION ALL
    (SELECT * FROM matches
     WHERE (SELECT fallback FROM decision)
       AND (NOT :has_after::boolean OR (last_name, id) < (:after_value::text, :after_id::uuid))
     ORDER BY last_name DESC, id DESC LIMIT :page_limit::bigint)
) page
ORDER BY last_name DESC, id DESC;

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
-- RETURNING obtiene también el usuario ganador de un alta concurrente; `inserted`
-- (xmax = 0) distingue la fila creada por esta sentencia de la que ya existía.
INSERT INTO users (first_name, last_name, email, auth_issuer, auth_subject)
VALUES (:name, '', :email, :issuer, :subject)
ON CONFLICT (auth_issuer, auth_subject)
DO UPDATE SET auth_subject = EXCLUDED.auth_subject
RETURNING id, email, first_name, last_name, (xmax = 0) AS inserted;

--! delete_account
-- Baja de la cuenta y de sus productos en una sola sentencia atómica. La FK
-- ON DELETE RESTRICT se comprueba al final de la sentencia completa, cuando el
-- CTE ya ha borrado los productos; no hace falta una transacción explícita.
WITH deleted_products AS (
    DELETE FROM products
    WHERE user_id = :id
)
DELETE FROM users
WHERE id = :id;
