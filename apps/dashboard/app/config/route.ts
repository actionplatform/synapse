export const dynamic = "force-dynamic";

export const GET = () => Response.json({ server: process.env.SYNAPSE_API ?? "http://127.0.0.1:7878" });
