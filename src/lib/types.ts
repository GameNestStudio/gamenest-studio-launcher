/** The two areas of the shop. */
export type Kind = "game" | "software";

export type GameStatus = "available" | "coming-soon";

export interface Achievement {
  id: string;
  name: string;
  description: string;
}

export interface ReleaseNote {
  version: string;
  date: string;
  title: string | null;
  items: string[];
}

/** A game or a program as the shop knows it. Comes from the catalog (games.json + GitHub release). */
export interface Game {
  id: string;
  kind: Kind;
  name: string;
  tagline: string;
  description: string;
  status: GameStatus;
  version: string;
  sizeBytes: number;
  tags: string[];
  /** Two colours for the generated cover art of entries without a logo. */
  palette: [string, string];
  achievements: Achievement[];
  releaseNotes: ReleaseNote[];
  /** The launcher hands the GameNest sign-in to this game at start. */
  account?: boolean;
  /** The https address of its logo from the list. The picture itself comes from `getItemIcon`. */
  icon?: string | null;
}

export interface CatalogView {
  games: Game[];
  software: Game[];
  offline: boolean;
  fetchedAt: string | null;
  error: string | null;
}

/** A game in the player's library: the account's copy plus what has not reached the server yet. */
export interface LibraryEntry {
  gameId: string;
  addedAt: string;
  playtimeMinutes: number;
  lastPlayedAt: string | null;
  unlocked: Record<string, string>;
}

/** What is installed on this PC. */
export interface Installation {
  gameId: string;
  version: string;
  installedAt: string;
  kind: Kind;
  /** Godot packs have these two … */
  packFile?: string;
  runtime?: string;
  /** … everything else its own program. */
  exe?: string;
}

export type DownloadPhase = "game" | "unpack" | "runtime" | "done";
export type DownloadState = "queued" | "downloading" | "paused" | "failed" | "done";

export interface DownloadJob {
  gameId: string;
  version: string;
  isUpdate: boolean;
  phase: DownloadPhase;
  totalBytes: number;
  doneBytes: number;
  bytesPerSecond: number;
  state: DownloadState;
  error: string | null;
  finishedAt: string | null;
}

export interface InstallProgress {
  gameId: string;
  phase: DownloadPhase;
  doneBytes: number;
  totalBytes: number;
  bytesPerSecond: number;
}

export interface RunningInfo {
  gameId: string;
  startedAt: string;
  elapsedSeconds: number;
}

export interface GameExited {
  gameId: string;
  seconds: number;
  entry: LibraryEntry | null;
}

/** The GameNest account as the launcher sees it. */
export interface AccountStatus {
  signedIn: boolean;
  username: string | null;
  memberSince: string | null;
  /** False while the GameNest server cannot be reached. */
  online: boolean;
  /** Switched on by the player: nothing goes to the GameNest server. */
  offlineMode: boolean;
  /** Entries (playtime, games, achievements) not yet on the server. */
  pending: number;
}

/** An account remembered on this PC, as the account switcher shows it. */
export interface KnownAccount {
  userId: string;
  email: string;
  username: string | null;
  active: boolean;
  /** It has a saved sign-in, so switching needs no password. */
  canSwitch: boolean;
  /** Entries not yet on the server. */
  pending: number;
}

export interface Settings {
  offlineMode: boolean;
  minimizeOnPlay: boolean;
}

export interface StorageInfo {
  folder: string;
  usedBytes: number;
}

export interface UpdateCheck {
  current: string;
  available: string | null;
}

/** What quitting would cut short (the Rust side asks the window). */
export interface QuitRequest {
  game: string | null;
  downloading: boolean;
}

/** Whether the player asked for access to the games. */
export type GamesAccess = "none" | "requested";

/** The dialogs the title bar menu opens. */
export type MenuDialog = "switch" | "signout" | "offline" | "update";

export interface RunningGame {
  gameId: string;
  startedAt: number;
}

export type Route =
  | { name: "shop"; section?: Kind }
  | { name: "shop-game"; gameId: string; kind?: Kind }
  | { name: "library"; gameId?: string }
  | { name: "achievements" }
  | { name: "downloads" }
  | { name: "profile"; username?: string }
  | { name: "settings" };

export type Visibility = "everyone" | "friends" | "private";
export type ImageKind = "avatar" | "banner";
export type ImageFormat = "webp" | "jpeg";
export type Relation = "self" | "friend" | "incoming" | "outgoing" | "none";

export interface Person {
  userId: string;
  username: string;
  avatarVersion: number | null;
}

export interface ProfileGame {
  gameId: string;
  playtimeSeconds: number;
  lastPlayedAt: string | null;
}

export interface ProfileAchievement {
  gameId: string;
  achievementId: string;
  unlockedAt: string;
}

export interface ProfileDetails {
  games: ProfileGame[];
  playtimeSeconds: number;
  achievements: {
    total: number;
    perGame: Record<string, number>;
    recent: ProfileAchievement[];
  };
  friends: Person[];
}

export interface ProfileView {
  userId: string;
  username: string;
  memberSince: string;
  avatarVersion: number | null;
  bannerVersion: number | null;
  relation: Relation;
  visibility: Visibility | null;
  hidden: "friends" | "private" | null;
  details: ProfileDetails | null;
}

export interface FriendsOverview {
  me: Person;
  friends: Person[];
  incoming: Person[];
  outgoing: Person[];
}

export type SearchHit = Person & { relation: Relation };

export interface ProfileImage {
  dataUrl: string;
  version: number;
}
