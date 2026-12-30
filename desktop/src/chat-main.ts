import { installImageLightbox } from "./chat/image-lightbox";
import { initChatStore } from "./chat-state";
import { bindSidebarSearch } from "./chat/sidebar-search";
import { bootChat } from "./chat-boot";
import { showBootFailure } from "./chat";

installImageLightbox();
initChatStore();

try {
  bootChat();
  bindSidebarSearch();
} catch (error) {
  showBootFailure(error);
}
