import type { GatewayChatBootstrap } from "../types";
import { GatewayChatClient } from "./gatewayChat";
import { HermesChatTransport } from "./hermesChatTransport";
import { NodChatTransport } from "./nodChatTransport";

export type ChatTransportClient = GatewayChatClient | HermesChatTransport | NodChatTransport;

export function createChatTransportClient(bootstrap: GatewayChatBootstrap): ChatTransportClient {
  if (bootstrap.chatTransport === "hermes-api" || bootstrap.platform === "hermes") {
    return new HermesChatTransport(bootstrap);
  }
  if (bootstrap.chatTransport === "nod-api" || bootstrap.platform === "nod") {
    return new NodChatTransport(bootstrap);
  }
  return new GatewayChatClient(bootstrap);
}
