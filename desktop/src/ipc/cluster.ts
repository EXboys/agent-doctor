import { invoke } from "@tauri-apps/api/core";

export function getClusterStatus(): Promise<import("../types").ClusterStatus> {
  return invoke("get_cluster_status_command");
}

export function startLocalCluster(): Promise<import("../types").ClusterStatus> {
  return invoke("start_local_cluster_command");
}

export function cancelClusterInstall(): Promise<void> {
  return invoke("cancel_cluster_install_command");
}

export function stopCluster(): Promise<import("../types").ClusterStatus> {
  return invoke("stop_cluster_command");
}

export function activateClusterModel(modelId: string): Promise<import("../types").ClusterStatus> {
  return invoke("activate_cluster_model_command", { modelId });
}

export function scanLanClusters(): Promise<import("../types").LanClusterCandidate[]> {
  return invoke("scan_lan_clusters_command");
}

export function scanLlamaPeers(): Promise<string[]> {
  return invoke("scan_llama_peers_command");
}

export function connectRemoteCluster(
  hostOrUrl: string,
  modelId?: string | null,
): Promise<import("../types").ClusterStatus> {
  return invoke("connect_remote_cluster_command", {
    hostOrUrl,
    modelId: modelId ?? null,
  });
}

export function healLocalCluster(): Promise<import("../types").ClusterStatus> {
  return invoke("heal_local_cluster_command");
}

export function setClusterPairingCode(
  code?: string | null,
): Promise<import("../types").ClusterStatus> {
  return invoke("set_cluster_pairing_code_command", { code: code ?? null });
}

export function setClusterBackend(
  backend: import("../types").ClusterBackendKind,
): Promise<import("../types").ClusterStatus> {
  return invoke("set_cluster_backend_command", { backend });
}

export function setLlamaPeerHosts(peers: string): Promise<import("../types").ClusterStatus> {
  return invoke("set_llama_peer_hosts_command", { peers });
}

export function setClusterModelSource(
  source: "modelscope" | "huggingface",
): Promise<import("../types").ClusterStatus> {
  return invoke("set_cluster_model_source_command", { source });
}
