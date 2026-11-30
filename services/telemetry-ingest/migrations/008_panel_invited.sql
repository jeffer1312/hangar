-- Conta que entrou por convite não é a do dono: não vê o retrato do Hangar Connect (IPs e nomes de quem entra).
-- A do dono nasce pela linha de comando (set-user). Convite gasto ainda não foi podado: dá para marcar as atuais.
ALTER TABLE panel_users ADD COLUMN invited boolean NOT NULL DEFAULT false;
UPDATE panel_users SET invited = true WHERE id IN (SELECT used_by FROM panel_invites WHERE used_by IS NOT NULL);
