export interface InviteFields {
  deployment: string;
  code: string;
}

/** Parse a full invite link. The result is null when the input is not a link. */
export type ParseLink = (
  input: string,
) => Promise<{ origin: string; code: string } | null>;

/**
 * Put a new value in one field. When the value is an invite link, fill the
 * two fields from it. Keep what the user entered when the link conflicts
 * with it, so the user can correct the input.
 */
export async function fillInvite(
  fields: InviteFields,
  field: keyof InviteFields,
  input: string,
  parse: ParseLink,
): Promise<InviteFields> {
  const next = { ...fields, [field]: input };
  const invite = await parse(input);
  if (!invite) return next;
  if (field === "deployment" && fields.code && fields.code !== invite.code) {
    return next;
  }
  if (field === "code" && fields.deployment) {
    const existing = await parse(fields.deployment);
    if (
      existing
        ? existing.origin !== invite.origin
        : fields.deployment.replace(/\/$/, "") !== invite.origin
    ) {
      return next;
    }
  }
  return { deployment: input.trim(), code: invite.code };
}
