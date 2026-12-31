import { installImageLightbox } from "./chat/image-lightbox";
import { initChatStore } from "./chat-state";
import { bindSidebarSearch } from "./chat/sidebar-search";
import { bootChat } from "./chat-boot";
import { bindAskUnfold } from "./dock/toolbox-unfold";
import { showBootFailure } from "./chat";

installImageLightbox();
bindAskUnfold();
initChatStore();

try {
  bootChat();
  bindSidebarSearch();
} catch (error) {
  showBootFailure(error);
}
