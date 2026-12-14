import { t } from "../i18n";

export interface BeginnerStarterCard {
  id: string;
  title: string;
  hint: string;
  /** Dropped into the composer for the user to edit or send right away. */
  prompt: string;
}

/**
 * Plain-language everyday starter cards shown in an empty chat so beginners
 * never stare at a blank box wondering what to type first.
 */
export function beginnerStarterCards(): BeginnerStarterCard[] {
  return [
    {
      id: "folder",
      title: t("chat.starterFolderTitle"),
      hint: t("chat.starterFolderHint"),
      prompt: t("chat.starterFolderPrompt"),
    },
    {
      id: "report",
      title: t("chat.starterReportTitle"),
      hint: t("chat.starterReportHint"),
      prompt: t("chat.starterReportPrompt"),
    },
    {
      id: "plan",
      title: t("chat.starterPlanTitle"),
      hint: t("chat.starterPlanHint"),
      prompt: t("chat.starterPlanPrompt"),
    },
    {
      id: "explain",
      title: t("chat.starterExplainTitle"),
      hint: t("chat.starterExplainHint"),
      prompt: t("chat.starterExplainPrompt"),
    },
  ];
}
