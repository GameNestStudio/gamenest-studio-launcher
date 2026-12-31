import type { Relation, Visibility } from "./types";

export type FriendActionKind = "request" | "accept" | "decline" | "cancel" | "remove";

/** The relation after a friend action succeeded; `returned` is what `friendAction` resolved to. */
export function relationAfter(action: FriendActionKind, returned: string | null): Relation {
  switch (action) {
    case "request":
      return returned === "friend" ? "friend" : "outgoing";
    case "accept":
      return "friend";
    default:
      return "none";
  }
}

/** No name, or the signed-in player's own name (ignoring case), means the own profile. */
export function isOwnProfile(username: string | undefined, own: string | null | undefined): boolean {
  if (username === undefined || username === "") return true;
  return own != null && username.toLowerCase() === own.toLowerCase();
}

export const visibilityWord: Record<Visibility, string> = {
  everyone: "alle",
  friends: "Freunde",
  private: "nur mich",
};
