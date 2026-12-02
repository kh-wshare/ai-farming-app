// Farm assistant (FR-14). Asks farm-api; in demo mode (DEMO_AUTH) answers the suggested questions
// with the replies from the design, since farm-api has no assistant route yet.
import { api, type AssistantReply, DEMO_AUTH } from "./api";

export type SuggestionId = "water" | "wait" | "harvest" | "chili";

export const SUGGESTIONS: SuggestionId[] = ["water", "wait", "harvest", "chili"];

/** The reply, or null when demo mode has no answer for a typed question. */
export async function askAssistant(
  message: string,
  suggestion?: SuggestionId
): Promise<AssistantReply | null> {
  if (!DEMO_AUTH) return api.ask(message);
  await new Promise((resolve) => setTimeout(resolve, 900));
  return suggestion ? demoReply(suggestion) : null;
}

function todayAt(hour: number, minute: number): string {
  const now = new Date();
  return new Date(now.getFullYear(), now.getMonth(), now.getDate(), hour, minute).toISOString();
}

function demoReply(id: SuggestionId): AssistantReply {
  switch (id) {
    case "water":
      return {
        text: "Your soil sensor reads 18% this morning. Rice at tillering grows best at 25–35%. No rain is forecast for 3 days, so the field will keep drying.",
        sources: [
          { kind: "sensor", name: "Soil sensor A", at: todayAt(6, 8) },
          { kind: "forecast", at: todayAt(5, 0) },
          { kind: "advice", at: todayAt(6, 12), decision_id: "" },
        ],
      };
    case "wait":
      return {
        text: "It can, but the plants will be under more stress. If you wait, water before 07:00 tomorrow, while it is still cool.",
        sources: [],
        advice_only: true,
      };
    case "harvest":
      return {
        text: "River plot is heading now. Rice is usually ready 30 to 35 days after heading, so plan for early next month. Harvest when about 85% of the grains have turned golden.",
        sources: [{ kind: "forecast", at: todayAt(5, 0) }],
      };
    case "chili":
      return {
        text: "Soil moisture in the vegetable garden is 24%, just above its 22% target, and no pests have been reported there this week. Water it tomorrow morning, and scan a leaf if you see spots.",
        sources: [{ kind: "sensor", name: "Soil sensor A", at: todayAt(6, 10) }],
      };
  }
}
