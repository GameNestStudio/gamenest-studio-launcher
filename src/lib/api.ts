// The one place the UI talks to the Rust side. The GameNest server is only ever reached from Rust.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AccountStatus,
  CatalogView,
  FriendsOverview,
  GameExited,
  GamesAccess,
  InstallProgress,
  Installation,
  ImageKind,
  KnownAccount,
  LibraryEntry,
  ProfileImage,
  ProfileView,
  QuitRequest,
  RunningInfo,
  SearchHit,
  Settings,
  StorageInfo,
  UpdateCheck,
  Visibility,
} from "./types";

/** Error codes the Rust side uses when the player stops a download. */
export const PAUSED = "PAUSED";
export const CANCELLED = "CANCELLED";
/** Signing out would lose playtime that has not reached the server yet. */
export const UNSENT = "UNSENT";
/** The saved sign-in of the chosen account has ended; it needs the password again. */
export const SIGN_IN_AGAIN = "SIGN_IN_AGAIN";

export const accountStatus = () => invoke<AccountStatus>("account_status");
export const login = (email: string, password: string) => invoke<AccountStatus>("login", { email, password });
export const logout = (force: boolean) => invoke<void>("logout", { force });
export const syncNow = () => invoke<LibraryEntry[]>("sync_now");
export const listAccounts = () => invoke<KnownAccount[]>("list_accounts");
export const switchAccount = (userId: string) => invoke<AccountStatus>("switch_account", { userId });
export const forgetAccount = (userId: string, force: boolean) => invoke<void>("forget_account", { userId, force });
export const setOfflineMode = (on: boolean) => invoke<AccountStatus>("set_offline_mode", { on });

export const getSettings = () => invoke<Settings>("get_settings");
export const setMinimizeOnPlay = (on: boolean) => invoke<void>("set_minimize_on_play", { on });
export const storageInfo = () => invoke<StorageInfo>("storage_info");
export const openGamesFolder = () => invoke<void>("open_games_folder");
export const launcherVersion = () => invoke<string>("launcher_version");
export const checkLauncherUpdate = () => invoke<UpdateCheck>("check_launcher_update");
export const installLauncherUpdate = () => invoke<void>("install_launcher_update");
export const quitLauncher = () => invoke<void>("quit_launcher");

export const openWebsite = (page: "signup" | "reset" | "rules") => invoke<void>("open_website", { page });

export const getProfile = (username: string) => invoke<ProfileView>("get_profile", { username });
export const setProfileVisibility = (value: Visibility) => invoke<void>("set_profile_visibility", { value });
/** `data` is plain base64 without the `data:` prefix; resolves to the new picture version. */
export const setProfileImage = (kind: ImageKind, data: string) => invoke<number>("set_profile_image", { kind, data });
export const removeProfileImage = (kind: ImageKind) => invoke<void>("remove_profile_image", { kind });
export const getProfileImage = (userId: string, kind: ImageKind) =>
  invoke<ProfileImage | null>("get_profile_image", { userId, kind });
export const getFriends = () => invoke<FriendsOverview>("get_friends");
export const searchPlayers = (query: string) => invoke<SearchHit[]>("search_players", { query });
/** Resolves to the new relation for `request` ("outgoing" or "friend"), otherwise null. */
export const friendAction = (username: string, action: "request" | "accept" | "decline" | "cancel" | "remove") =>
  invoke<string | null>("friend_action", { username, action });

export const gamesAccess = () => invoke<GamesAccess>("games_access");
/** Asking twice is harmless. */
export const requestGamesAccess = () => invoke<GamesAccess>("request_games_access");

export const getCatalog = (refresh: boolean) => invoke<CatalogView>("get_catalog", { refresh });
/** The logo of a game or a program as PNG bytes; rejects when it has none or it cannot be loaded. */
export const getItemIcon = (gameId: string) => invoke<ArrayBuffer | number[]>("get_item_icon", { gameId });
export const getLibrary = () => invoke<LibraryEntry[]>("get_library");
export const claimGame = (gameId: string) => invoke<LibraryEntry[]>("claim_game", { gameId });
export const getInstalls = () => invoke<Installation[]>("get_installs");
export const installGame = (gameId: string) => invoke<Installation>("install_game", { gameId });
export const pauseInstall = (gameId: string) => invoke<void>("pause_install", { gameId });
export const cancelInstall = (gameId: string) => invoke<void>("cancel_install", { gameId });
export const uninstallGame = (gameId: string) => invoke<void>("uninstall_game", { gameId });
export const launchGame = (gameId: string) => invoke<RunningInfo>("launch_game", { gameId });
export const launchSoftware = (gameId: string) => invoke<void>("launch_software", { gameId });
export const stopGame = () => invoke<void>("stop_game");
export const getRunningGame = () => invoke<RunningInfo | null>("running_game");

export const onInstallProgress = (handler: (progress: InstallProgress) => void): Promise<UnlistenFn> =>
  listen<InstallProgress>("install-progress", (event) => handler(event.payload));

export const onGameExited = (handler: (exit: GameExited) => void): Promise<UnlistenFn> =>
  listen<GameExited>("game-exited", (event) => handler(event.payload));

export const onLibraryChanged = (handler: (library: LibraryEntry[]) => void): Promise<UnlistenFn> =>
  listen<LibraryEntry[]>("library-changed", (event) => handler(event.payload));

export const onAccountChanged = (handler: (status: AccountStatus) => void): Promise<UnlistenFn> =>
  listen<AccountStatus>("account-changed", (event) => handler(event.payload));

export const onQuitRequested = (handler: (request: QuitRequest) => void): Promise<UnlistenFn> =>
  listen<QuitRequest>("quit-requested", (event) => handler(event.payload));

export function errorText(error: unknown): string {
  return typeof error === "string" ? error : error instanceof Error ? error.message : String(error);
}
